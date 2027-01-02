//! Zangetsu's own sources: one JavaScript file each, with functions such as
//! `search` and `getVideoSources`.

use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, VecDeque},
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use aes::Aes256;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use ctr::{
    Ctr128BE,
    cipher::{KeyIvInit, StreamCipher},
};
use serde_json::Value;

use crate::{
    Error, Result,
    engine::{Engine, quote},
    web::{Request, Web},
};

const BOOTSTRAP: &str = include_str!("../../../assets/js/bootstrap.js");
const PROVIDER: &str = include_str!("../../../assets/js/provider.js");
const CHEERIO: &str = include_str!("../../../assets/js/lnreader_cheerio.js");
const MANGAYOMI: &str = include_str!("../../../assets/js/mangayomi.js");
const EXTRACTOR: &str = include_str!("../../../assets/js/extractor.js");
/// Ours, for hosts that many sources use.
const EXTRACTORS: [(&str, &str); 4] = [
    (
        "doodstream",
        include_str!("../../../assets/js/extractors/doodstream.js"),
    ),
    (
        "mp4upload",
        include_str!("../../../assets/js/extractors/mp4upload.js"),
    ),
    (
        "okru",
        include_str!("../../../assets/js/extractors/okru.js"),
    ),
    (
        "streamlare",
        include_str!("../../../assets/js/extractors/streamlare.js"),
    ),
];
/// Requests of one source at the same time. The others wait.
const MOST_REQUESTS: usize = 16;

/// Answers a call by its number.
const CALL: &str = "
globalThis.__start = function(number, method, args) {
  __callProvider(__ONLY, method, args).then(
    function(value) { sendMessage('done', JSON.stringify([number, value, null])); },
    function(error) { sendMessage('done', JSON.stringify([number, null, String(error)])); }
  );
};";

enum Event {
    Call {
        method: String,
        arguments: Value,
        until: Instant,
        reply: mpsc::Sender<Result<Value>>,
    },
    Settings(Value),
    Fetched(String, std::result::Result<String, String>, Option<String>),
    Stop,
}

/// A running source. Dropping the last one ends its thread.
#[derive(Clone)]
pub struct Script(Arc<Handle>);

struct Handle {
    events: mpsc::Sender<Event>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.events.send(Event::Stop);
    }
}

fn wrap(shell: &str, id: &str, code: &str) -> String {
    // The code last, because it may contain the other mark.
    shell
        .replace("__ID__", &quote(id))
        .replacen("__CODE__", code, 1)
}

impl Script {
    /// Fails when the file isn't a working source.
    pub fn start(id: &str, code: &str, settings: Value, web: Arc<Web>) -> Result<Self> {
        let mut parts: Vec<String> = EXTRACTORS
            .iter()
            .map(|(name, code)| wrap(EXTRACTOR, name, code))
            .collect();
        parts.push(wrap(PROVIDER, id, code));
        Self::start_parts(id, parts, settings, web)
    }

    /// A Mangayomi source. `about` is what its repo says about it.
    pub fn start_mangayomi(
        id: &str,
        about: &Value,
        code: &str,
        settings: Value,
        web: Arc<Web>,
    ) -> Result<Self> {
        let shell = MANGAYOMI.replacen("__SOURCE__", &about.to_string(), 1);
        let parts = vec![CHEERIO.into(), wrap(&shell, id, code)];
        Self::start_parts(id, parts, settings, web)
    }

    fn start_parts(id: &str, parts: Vec<String>, settings: Value, web: Arc<Web>) -> Result<Self> {
        let (events, received) = mpsc::channel();
        let (ready, is_ready) = mpsc::channel();
        let weak = events.clone();
        let id = id.to_owned();
        std::thread::Builder::new()
            .name("source".into())
            .stack_size(4 << 20)
            .spawn(move || {
                let host = match Host::new(id, parts, settings, web, weak) {
                    Ok(host) => host,
                    Err(error) => return drop(ready.send(Err(error))),
                };
                let _ = ready.send(Ok(()));
                host.run(&received);
            })
            .map_err(|error| Error::Source(error.to_string()))?;
        is_ready.recv().unwrap_or(Err(Error::Closed))?;
        Ok(Self(Arc::new(Handle { events })))
    }

    /// Waits for the answer, so call it from a background thread.
    pub fn call(&self, method: &str, arguments: Value, time: Duration) -> Result<Value> {
        let (reply, answer) = mpsc::channel();
        let event = Event::Call {
            method: method.into(),
            arguments,
            until: Instant::now() + time,
            reply,
        };
        self.0.events.send(event).map_err(|_| Error::Closed)?;
        answer
            // The source's own limit comes first and says more.
            .recv_timeout(time + Duration::from_secs(12))
            .unwrap_or(Err(Error::Closed))
    }

    pub fn set_settings(&self, settings: Value) {
        let _ = self.0.events.send(Event::Settings(settings));
    }
}

struct Call {
    until: Instant,
    reply: mpsc::Sender<Result<Value>>,
    /// A website that asked for a check while this ran.
    check: Option<String>,
}

type Messages = Rc<RefCell<VecDeque<(String, String)>>>;

struct Host {
    id: String,
    /// Run in this order to start the source.
    parts: Vec<String>,
    settings: Value,
    web: Arc<Web>,
    events: mpsc::Sender<Event>,
    engine: Engine,
    messages: Messages,
    calls: HashMap<u64, Call>,
    last: u64,
    timers: BinaryHeap<Reverse<(Instant, String)>>,
    requests: VecDeque<(String, Request)>,
    fetching: usize,
}

impl Host {
    fn new(
        id: String,
        parts: Vec<String>,
        settings: Value,
        web: Arc<Web>,
        events: mpsc::Sender<Event>,
    ) -> Result<Self> {
        let messages = Messages::default();
        let engine = Self::load(&id, &parts, &settings, &messages)?;
        Ok(Self {
            id,
            parts,
            settings,
            web,
            events,
            engine,
            messages,
            calls: HashMap::new(),
            last: 0,
            timers: BinaryHeap::new(),
            requests: VecDeque::new(),
            fetching: 0,
        })
    }

    fn load(id: &str, parts: &[String], settings: &Value, messages: &Messages) -> Result<Engine> {
        let ear = messages.clone();
        let engine = Engine::new(move |channel, text| ear.borrow_mut().push_back((channel, text)))?;
        engine.run(BOOTSTRAP)?;
        engine.run(&format!("globalThis.__ONLY = {};{CALL}", quote(id)))?;
        engine.run(&format!("__settings[__ONLY] = {settings};"))?;
        for part in parts {
            engine.run(part)?;
        }
        engine.settle()?;
        Ok(engine)
    }

    fn run(mut self, events: &mpsc::Receiver<Event>) {
        loop {
            let now = Instant::now();
            let next = self
                .timers
                .peek()
                .map(|Reverse((time, _))| *time)
                .into_iter()
                .chain(self.calls.values().map(|call| call.until))
                .min();
            let wait = next.map_or(Duration::from_secs(3600), |time| time - now);
            match events.recv_timeout(wait) {
                Ok(Event::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Ok(event) => self.take(event),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            self.advance();
        }
    }

    fn take(&mut self, event: Event) {
        match event {
            Event::Call {
                method,
                arguments,
                until,
                reply,
            } => {
                self.last += 1;
                let code = format!(
                    "__start({}, {}, {})",
                    self.last,
                    quote(&method),
                    quote(&arguments.to_string())
                );
                let call = Call {
                    until,
                    reply,
                    check: None,
                };
                self.calls.insert(self.last, call);
                self.enter(&code);
            }
            Event::Stop => {}
            Event::Settings(settings) => {
                self.settings = settings;
                self.enter(&format!("__settings[__ONLY] = {};", self.settings));
            }
            Event::Fetched(id, answer, check) => {
                self.fetching = self.fetching.saturating_sub(1);
                if let Some(url) = check {
                    for call in self.calls.values_mut() {
                        call.check.get_or_insert_with(|| url.clone());
                    }
                }
                let id = quote(&id);
                self.enter(&match answer {
                    Ok(answer) => format!("__resolveFetch({id}, {})", quote(&answer)),
                    Err(error) => format!("__rejectFetch({id}, {})", quote(&error)),
                });
            }
        }
    }

    /// Runs code in the source. One that hangs is thrown away and loaded again,
    /// so that the next call finds a working one.
    fn enter(&mut self, code: &str) {
        let ended = self.engine.run(code).and_then(|_| self.engine.settle());
        if ended == Err(Error::Timeout) {
            for (_, call) in self.calls.drain() {
                let _ = call.reply.send(Err(Error::Timeout));
            }
            self.timers.clear();
            self.requests.clear();
            self.messages.borrow_mut().clear();
            if let Ok(engine) = Self::load(&self.id, &self.parts, &self.settings, &self.messages) {
                self.engine = engine;
            }
        }
    }

    fn advance(&mut self) {
        loop {
            let message = self.messages.borrow_mut().pop_front();
            if let Some((channel, text)) = message {
                self.hear(&channel, &text);
                continue;
            }
            let now = Instant::now();
            if self
                .timers
                .peek()
                .is_some_and(|Reverse((time, _))| *time <= now)
                && let Some(Reverse((_, id))) = self.timers.pop()
            {
                self.enter(&format!("__fireTimer({})", quote(&id)));
                continue;
            }
            break;
        }
        let now = Instant::now();
        self.calls.retain(|_, call| {
            let late = call.until <= now;
            if late {
                let _ = call
                    .reply
                    .send(Err(check_or(call.check.take(), Error::Timeout)));
            }
            !late
        });
        while self.fetching < MOST_REQUESTS
            && let Some((id, request)) = self.requests.pop_front()
        {
            self.fetch(id, request);
        }
    }

    fn hear(&mut self, channel: &str, text: &str) {
        let message: Value = serde_json::from_str(text).unwrap_or_default();
        let id = message["id"].as_str().unwrap_or_default().to_owned();
        match channel {
            "done" => {
                let Some(call) = message[0]
                    .as_u64()
                    .and_then(|number| self.calls.remove(&number))
                else {
                    return;
                };
                let answer = match (message[1].as_str(), message[2].as_str()) {
                    (Some(value), _) => read(value),
                    (_, Some(error)) if error.contains("missing method") => Err(Error::Missing),
                    (_, error) => Err(check_or(
                        call.check,
                        Error::Source(error.unwrap_or_default().into()),
                    )),
                };
                let _ = call.reply.send(answer);
            }
            "fetch" => match serde_json::from_value::<Request>(message) {
                Ok(request) => self.requests.push_back((id, request)),
                Err(error) => {
                    self.enter(&format!(
                        "__rejectFetch({}, {})",
                        quote(&id),
                        quote(&error.to_string())
                    ));
                }
            },
            "timer" => {
                let time = message["ms"].as_f64().unwrap_or(0.0).clamp(0.0, 3.6e6);
                let time = Instant::now() + Duration::from_millis(time as u64);
                self.timers.push(Reverse((time, id)));
            }
            "crypto" => {
                let id = quote(&id);
                let code = match calculate(&message) {
                    Some(value) => format!("__resolveCrypto({id}, {})", quote(&value)),
                    None => format!("__rejectCrypto({id}, 'This can\\'t be calculated')"),
                };
                self.enter(&code);
            }
            _ => {
                let said = message["message"].as_str().unwrap_or_default();
                let said: String = said.chars().take(500).collect();
                eprintln!("source {}: {said}", self.id);
            }
        }
    }

    fn fetch(&mut self, id: String, request: Request) {
        self.fetching += 1;
        let (web, events) = (self.web.clone(), self.events.clone());
        let failed_id = id.clone();
        let started = std::thread::Builder::new()
            .name("source web".into())
            .spawn(move || {
                let answer = web.fetch(&request);
                let check = answer
                    .as_ref()
                    .is_ok_and(|answer| answer.wants_check())
                    .then(|| request.url.clone());
                let answer = answer.and_then(|answer| {
                    serde_json::to_string(&*answer).map_err(|error| error.to_string())
                });
                let _ = events.send(Event::Fetched(id, answer, check));
            });
        if let Err(error) = started {
            let _ = self
                .events
                .send(Event::Fetched(failed_id, Err(error.to_string()), None));
        }
    }
}

fn check_or(check: Option<String>, error: Error) -> Error {
    check.map_or(error, |url| Error::Check { url })
}

/// Some sources give their answer as JSON inside a text.
fn read(text: &str) -> Result<Value> {
    let wrong = |error: serde_json::Error| Error::Source(error.to_string());
    let value: Value = serde_json::from_str(text).map_err(wrong)?;
    match &value {
        Value::Null => Err(Error::Source("it gave nothing".into())),
        Value::String(inner) => Ok(serde_json::from_str(inner).unwrap_or(value)),
        _ => Ok(value),
    }
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    digits.len().is_multiple_of(2).then_some(())?;
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

fn calculate(message: &Value) -> Option<String> {
    let part = |name: &str| message[name].as_str();
    match part("op")? {
        "sha256" => {
            let hash = ring::digest::digest(&ring::digest::SHA256, part("message")?.as_bytes());
            Some(
                hash.as_ref()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect(),
            )
        }
        "aesCtrDecrypt" => {
            let (key, counter) = (from_hex(part("keyHex")?)?, from_hex(part("counterHex")?)?);
            let mut data = BASE64_STANDARD.decode(part("dataB64")?).ok()?;
            Ctr128BE::<Aes256>::new_from_slices(&key, &counter)
                .ok()?
                .apply_keystream(&mut data);
            Some(String::from_utf8_lossy(&data).into_owned())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;

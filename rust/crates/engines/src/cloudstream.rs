use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

use serde_json::{Value, json};

use crate::{
    Error, Java, Result,
    java::{all_jars, stop},
};

const LOG_LINES: usize = 20;

/// The CloudStream engine. Requests can run at the same time from many threads.
pub struct CloudStream {
    child: Child,
    input: Mutex<Option<ChildStdin>>,
    shared: Arc<Mutex<Shared>>,
}

#[derive(Default)]
struct Shared {
    last_id: u64,
    waiting: HashMap<u64, Sender<Value>>,
    stopped: bool,
    log: VecDeque<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CloudStream {
    /// `jars` is the engine's folder and `data` is where it keeps its files.
    /// The second value brings what the engine reports without being asked.
    pub fn start(
        java: &Java,
        jars: &Path,
        data: &Path,
        max_heap_mb: u32,
    ) -> Result<(Self, Receiver<Value>)> {
        std::fs::create_dir_all(data)?;
        let mut child = java
            .command(max_heap_mb)
            .arg("-cp")
            .arg(all_jars(jars))
            .args(["dev.akash.cs3engine.jvm.MainKt", "--stdio"])
            .arg(data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let (Some(input), Some(output), Some(log)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(Error::Start("no connection to the engine".into()));
        };
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (events, received) = mpsc::channel();
        let answers = shared.clone();
        thread::spawn(move || read_answers(output, &answers, &events));
        let logs = shared.clone();
        thread::spawn(move || {
            each_line(log, |line| {
                let mut shared = lock(&logs);
                if shared.log.len() == LOG_LINES {
                    shared.log.pop_front();
                }
                shared.log.push_back(line);
            });
        });
        let engine = Self {
            child,
            input: Mutex::new(Some(input)),
            shared,
        };
        engine.call("hello", json!({}), Duration::from_secs(40))?;
        Ok((engine, received))
    }

    pub fn is_running(&self) -> bool {
        !lock(&self.shared).stopped
    }

    pub fn call(&self, method: &str, params: Value, limit: Duration) -> Result<Value> {
        let (answer, answered) = mpsc::channel();
        let id = {
            let mut shared = lock(&self.shared);
            if shared.stopped {
                return Err(stopped(&shared));
            }
            shared.last_id += 1;
            let id = shared.last_id;
            shared.waiting.insert(id, answer);
            id
        };
        let mut line = json!({ "id": id, "method": method, "params": params }).to_string();
        line.push('\n');
        let sent = lock(&self.input)
            .as_mut()
            .is_some_and(|input| input.write_all(line.as_bytes()).is_ok() && input.flush().is_ok());
        if !sent {
            let mut shared = lock(&self.shared);
            shared.waiting.remove(&id);
            return Err(stopped(&shared));
        }
        let mut answer = match answered.recv_timeout(limit) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Timeout) => {
                lock(&self.shared).waiting.remove(&id);
                return Err(Error::Timeout(limit));
            }
            Err(RecvTimeoutError::Disconnected) => return Err(stopped(&lock(&self.shared))),
        };
        if let Some(error) = answer.get("error").filter(|error| !error.is_null()) {
            let text = |key: &str| error[key].as_str().unwrap_or("unknown").to_owned();
            return Err(Error::Failed {
                kind: text("type"),
                message: text("message"),
            });
        }
        Ok(answer["result"].take())
    }
}

impl Drop for CloudStream {
    fn drop(&mut self) {
        // Closing its input asks the engine to finish.
        lock(&self.input).take();
        stop(&mut self.child, Duration::from_secs(2));
    }
}

fn stopped(shared: &Shared) -> Error {
    let lines: Vec<_> = shared.log.iter().map(String::as_str).collect();
    Error::Stopped(lines.join("\n"))
}

fn read_answers(output: impl Read, shared: &Mutex<Shared>, events: &Sender<Value>) {
    each_line(output, |line| {
        // Extensions can print anything, so skip what isn't for us.
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            return;
        };
        match message["id"].as_u64() {
            Some(id) => {
                let waiting = lock(shared).waiting.remove(&id);
                if let Some(waiting) = waiting {
                    let _ = waiting.send(message);
                }
            }
            None => {
                let _ = events.send(message);
            }
        }
    });
    let mut shared = lock(shared);
    shared.stopped = true;
    // Everyone still waiting is told that no answer will come.
    shared.waiting.clear();
}

/// Reads bytes, not text: one wrong character must not end the connection.
fn each_line(source: impl Read, mut on_line: impl FnMut(String)) {
    let mut source = BufReader::new(source);
    let mut line = Vec::new();
    while source
        .read_until(b'\n', &mut line)
        .is_ok_and(|read| read > 0)
    {
        on_line(String::from_utf8_lossy(&line).trim_end().to_owned());
        line.clear();
    }
}

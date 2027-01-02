//! Plugins of Nuvio: each call starts a fresh engine, and a plugin gets only
//! what it is asked about and its own settings.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::{Value, json};

use crate::{
    Error, Result,
    engine::{Engine, quote},
    web::{Request, Web},
};

const SHELL: [&str; 3] = [
    include_str!("../../../assets/js/lnreader_cheerio.js"),
    include_str!("../../../assets/js/nuvio_harness.js"),
    include_str!("../../../assets/js/nuvio_cryptojs.js"),
];
pub const LONGEST: Duration = Duration::from_secs(15);
/// How often the plugin's own timers are looked at.
const PAUSE: Duration = Duration::from_millis(25);
const MOST_BYTES: usize = 2 << 20;

pub struct Plugin<'a> {
    pub id: &'a str,
    pub code: &'a str,
    pub settings: &'a Value,
    pub tmdb_key: Option<&'a str>,
}

/// Runs one function of a plugin. `stop` ends it early, when nobody waits for
/// the answer any more.
pub fn run(
    plugin: &Plugin<'_>,
    function: &str,
    arguments: &Value,
    web: &Arc<Web>,
    time: Duration,
    stop: &AtomicBool,
) -> Result<Value> {
    let until = Instant::now() + time;
    let engine = Engine::new(|_, _| {})?;
    let mut random = [0; 4096];
    getrandom::fill(&mut random).map_err(|error| Error::Source(error.to_string()))?;
    let random = BASE64_STANDARD.encode(random);
    engine.run(&format!("globalThis.__nuvioEntropy = '{random}';"))?;
    for part in SHELL {
        engine.run(part)?;
    }
    let key = plugin.tmdb_key.map_or_else(String::new, |key| {
        format!("globalThis.TMDB_API_KEY = {};", quote(key))
    });
    engine.run(&format!(
        "globalThis.SCRAPER_ID = {};
globalThis.SCRAPER_SETTINGS = {};
{key}
__nuvioStart(() => {{
  const module = {{exports:{{}}}};
  const exports = module.exports;
  (function(module, exports) {{
{}
  }})(module, exports);
  const method = {};
  const owner = typeof module.exports[method] === 'function' ? module.exports : globalThis;
  return owner[method]?.(...{arguments});
}});",
        quote(plugin.id),
        plugin.settings,
        plugin.code,
        quote(function)
    ))?;
    let (send, answers) = mpsc::channel::<(i64, Option<Value>)>();
    loop {
        engine.settle()?;
        let result = engine.run("__nuvioResult()")?;
        if result != "pending" {
            // The shell says `null` when the plugin threw.
            let value: Value = serde_json::from_str(&result).unwrap_or_default();
            return if value.is_null() {
                Err(Error::Source("the plugin failed".into()))
            } else {
                Ok(value)
            };
        }
        let asked: Vec<Value> = serde_json::from_str(&engine.run("__nuvioPoll()")?)
            .map_err(|error| Error::Source(error.to_string()))?;
        for request in asked {
            let (web, send) = (web.clone(), send.clone());
            let id = request["id"].as_i64().unwrap_or_default();
            let started = std::thread::Builder::new()
                .name("plugin web".into())
                .spawn(move || drop(send.send((id, fetch(&web, request)))));
            if started.is_err() {
                return Err(Error::Source("too many requests".into()));
            }
        }
        if Instant::now() >= until {
            return Err(Error::Timeout);
        }
        if stop.load(Relaxed) {
            return Err(Error::Closed);
        }
        let mut next = answers.recv_timeout(PAUSE).ok();
        while let Some((id, answer)) = next {
            engine.run(&format!("__nuvioReply({id}, {});", json!(answer)))?;
            next = answers.try_recv().ok();
        }
    }
}

fn fetch(web: &Web, request: Value) -> Option<Value> {
    let request: Request = serde_json::from_value(request).ok()?;
    let answer = web.fetch(&request).ok()?;
    (answer.bytes.len() <= MOST_BYTES).then(|| {
        json!({
            "status": answer.status,
            "statusText": answer.status_text,
            "url": answer.url,
            "headers": answer.headers,
            "body": answer.body,
            "bodyBase64": BASE64_STANDARD.encode(&answer.bytes),
        })
    })
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    use super::*;

    fn run_code(code: &str, arguments: Value, stop: bool) -> Result<Value> {
        let plugin = Plugin {
            id: "p",
            code,
            settings: &json!({ "a": 1 }),
            tmdb_key: Some("k"),
        };
        let time = Duration::from_secs(3);
        let stop = AtomicBool::new(stop);
        run(
            &plugin,
            "getStreams",
            &arguments,
            &Arc::default(),
            time,
            &stop,
        )
    }

    #[test]
    fn gives_plugins_what_they_expect() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", server.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let body = b"<a class='t'>\xffHi</a>";
            let head = format!(
                "HTTP/1.1 200 OK\r\nX-A: b\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            stream.write_all(&[head.as_bytes(), body].concat()).unwrap();
        });
        let code = "
            const cheerio = require('cheerio'); const CryptoJS = require('crypto-js');
            async function getStreams(url, type) {
                const page = await fetch(url, { headers: { A: 'b' } });
                const bytes = new Uint8Array(await page.arrayBuffer());
                await new Promise(done => setTimeout(done, 40));
                return [cheerio.load(await page.text())('.t').text(), bytes[13], page.headers.get('x-a'),
                    CryptoJS.MD5('a').toString(), SCRAPER_ID, SCRAPER_SETTINGS.a, TMDB_API_KEY, type,
                    new URL('../b?c=1', 'https://x.y/a/d/e').href, crypto.getRandomValues(new Uint8Array(4)).length];
            }
            module.exports = { getStreams };";
        let answer = run_code(code, json!([url, "tv"]), false).unwrap();
        assert_eq!(
            answer,
            json!([
                "\u{fffd}Hi",
                255,
                "b",
                "0cc175b9c0f1b6a831c399e269772661",
                "p",
                1,
                "k",
                "tv",
                "https://x.y/a/b?c=1",
                4
            ])
        );
    }

    #[test]
    fn broken_slow_and_unwanted_plugins_end() {
        assert!(matches!(
            run_code(
                "module.exports.getStreams = () => { throw 1 }",
                json!([]),
                false
            ),
            Err(Error::Source(_))
        ));
        assert!(matches!(
            run_code("}", json!([]), false),
            Err(Error::Source(_))
        ));
        // A plugin without the function gives nothing, which isn't an error.
        assert_eq!(run_code("", json!([]), false), Ok(json!([])));
        let forever = "module.exports.getStreams = () => new Promise(() => {})";
        assert_eq!(run_code(forever, json!([]), false), Err(Error::Timeout));
        assert_eq!(run_code(forever, json!([]), true), Err(Error::Closed));
    }
}

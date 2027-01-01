//! A normal browser window where the person passes a site's Cloudflare check.
//! Nothing here solves the check. Windows only for now: task 15 does the rest.

use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder},
    platform::{run_return::EventLoopExtRunReturn, windows::EventLoopBuilderExtWindows},
    window::WindowBuilder,
};
use wry::{WebContext, WebViewBuilder};

use super::sources::Session;

const LOOK_EVERY: Duration = Duration::from_millis(500);
const GIVE_UP_AFTER: Duration = Duration::from_secs(300);
/// The page reloads once the check is passed, so look twice before closing.
const LOOKS_NEEDED: u32 = 2;

const LOOK: &str = r##"(() => ({
    agent: navigator.userAgent,
    loaded: location.protocol.startsWith("http") && document.readyState === "complete",
    check: Boolean(window._cf_chl_opt)
        || Boolean(document.querySelector("#challenge-form, #challenge-running"))
        || /just a moment/i.test(document.title),
}))()"##;

/// Waits until the person passed the check or closed the window.
pub fn open(url: &str, profile: &Path) -> Result<Session, String> {
    let text = |error: &dyn std::fmt::Display| format!("Could not open the window: {error}");
    let mut events = EventLoopBuilder::new().with_any_thread(true).build();
    let window = WindowBuilder::new()
        .with_title("Pass the check. This window then closes by itself")
        .with_inner_size(LogicalSize::new(560., 720.))
        .with_always_on_top(true)
        .build(&events)
        .map_err(|error| text(&error))?;
    let mut context = WebContext::new(Some(profile.to_owned()));
    let page = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .build(&window)
        .map_err(|error| text(&error))?;

    let seen: Arc<Mutex<Option<Value>>> = Arc::default();
    let end = Instant::now() + GIVE_UP_AFTER;
    let mut passed = 0;
    eprintln!("check: the window is open");
    while Instant::now() < end {
        if closed_within(&mut events, LOOK_EVERY) {
            return Err("The window was closed before the check was passed.".into());
        }
        let look = seen.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(look) = look {
            let through = look["loaded"] == true && look["check"] == false;
            passed = if through { passed + 1 } else { 0 };
            if passed >= LOOKS_NEEDED {
                let cookies = page.cookies_for_url(url).map_err(|error| text(&error))?;
                return Ok(Session {
                    url: url.into(),
                    agent: look["agent"].as_str().unwrap_or_default().into(),
                    cookies: cookies
                        .iter()
                        .map(|cookie| {
                            json!({
                                "name": cookie.name(),
                                "value": cookie.value(),
                                "domain": cookie.domain().unwrap_or_default(),
                                "path": cookie.path().unwrap_or("/"),
                                "secure": cookie.secure().unwrap_or(false),
                                "httpOnly": cookie.http_only().unwrap_or(false),
                                "expires": cookie
                                    .expires_datetime()
                                    .map(|time| time.unix_timestamp() * 1000),
                            })
                        })
                        .collect(),
                });
            }
        }
        let answer = seen.clone();
        let _ = page.evaluate_script_with_callback(LOOK, move |look| {
            let look = serde_json::from_str(&look).ok();
            *answer.lock().unwrap_or_else(PoisonError::into_inner) = look;
        });
    }
    Err("The check took longer than 5 minutes.".into())
}

/// Keeps the window alive for a moment. Cookies are read outside of this,
/// because reading them needs the window's messages too.
fn closed_within(events: &mut EventLoop<()>, time: Duration) -> bool {
    let end = Instant::now() + time;
    let mut closed = false;
    events.run_return(|event, _, flow| {
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            closed = true;
        }
        *flow = if closed || Instant::now() >= end {
            ControlFlow::Exit
        } else {
            ControlFlow::WaitUntil(end)
        };
    });
    closed
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
    };

    use super::*;

    fn answer(mut stream: TcpStream) {
        let passed = BufReader::new(&stream)
            .lines()
            .map_while(Result::ok)
            .take_while(|line| !line.is_empty())
            .any(|line| line.contains("clearance=yes"));
        let body = if passed {
            "<title>Site</title>Welcome"
        } else {
            "<title>Just a moment...</title><script>window._cf_chl_opt = {};
            setTimeout(() => {
                document.cookie = 'clearance=yes; path=/; max-age=600';
                location.reload();
            }, 1500)</script>"
        };
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    /// A page that acts like the check: it sets a cookie after a moment and
    /// loads again.
    fn website() -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/page", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in server.incoming() {
                // Browsers open spare connections and send nothing on them.
                std::thread::spawn(|| answer(stream.unwrap()));
            }
        });
        address
    }

    #[test]
    #[ignore = "opens a browser window"]
    fn waits_for_the_check_and_returns_the_session() {
        let profile = tempfile::tempdir().unwrap();
        // Twice, because a second source can need the window later.
        for _ in 0..2 {
            let began = Instant::now();
            let session = open(&website(), profile.path()).unwrap();
            eprintln!("the window took {:.1}s", began.elapsed().as_secs_f64());
            assert!(began.elapsed() < Duration::from_secs(60));
            assert!(session.agent.contains("Mozilla"), "{}", session.agent);
            let cookie = &session.cookies[0];
            assert_eq!(cookie["name"], "clearance");
            assert_eq!(cookie["value"], "yes");
            assert!(cookie["expires"].as_i64().unwrap() > 1_700_000_000_000);
        }
    }
}

//! One JavaScript engine (QuickJS), with limits. Use it from one thread.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use rquickjs::{CatchResultExt, Coerced, Context, Ctx, Function, Runtime};

use crate::{Error, Result};

const MEMORY: usize = 256 << 20;
const STACK: usize = 1 << 20;
/// Pure calculating without a pause. Waiting for a website doesn't count.
const LONGEST_RUN: Duration = Duration::from_secs(10);

/// Milliseconds since the engine started, after which a run is stopped.
struct Limit {
    start: Instant,
    until: Arc<AtomicU64>,
    run: Duration,
}

impl Limit {
    fn begin(&self) {
        let until = self.start.elapsed() + self.run;
        self.until.store(until.as_millis() as u64, Relaxed);
    }

    fn is_over(&self) -> bool {
        self.start.elapsed().as_millis() as u64 > self.until.load(Relaxed)
    }
}

pub struct Engine {
    context: Context,
    limit: Limit,
}

fn broken(error: impl std::fmt::Display) -> Error {
    Error::Source(error.to_string())
}

impl Engine {
    /// `receive` gets what the scripts send with `sendMessage(channel, text)`.
    pub fn new(receive: impl Fn(String, String) + 'static) -> Result<Self> {
        Self::with_limits(receive, LONGEST_RUN, MEMORY)
    }

    pub(crate) fn with_limits(
        receive: impl Fn(String, String) + 'static,
        run: Duration,
        memory: usize,
    ) -> Result<Self> {
        let runtime = Runtime::new().map_err(broken)?;
        runtime.set_memory_limit(memory);
        runtime.set_max_stack_size(STACK);
        let limit = Limit {
            start: Instant::now(),
            until: Arc::new(AtomicU64::new(0)),
            run,
        };
        let (start, until) = (limit.start, limit.until.clone());
        runtime.set_interrupt_handler(Some(Box::new(move || {
            start.elapsed().as_millis() as u64 > until.load(Relaxed)
        })));
        let context = Context::full(&runtime).map_err(broken)?;
        context
            .with(|ctx| {
                let send = Function::new(ctx.clone(), receive)?;
                ctx.globals().set("sendMessage", send)
            })
            .map_err(broken)?;
        Ok(Self { context, limit })
    }

    /// Runs code and gives its value as text.
    pub fn run(&self, code: &str) -> Result<String> {
        self.limit.begin();
        let answer = self.context.with(|ctx| {
            ctx.eval::<Coerced<String>, _>(code)
                .catch(&ctx)
                .map(|value| value.0)
                .map_err(|error| Error::Source(describe(&ctx, error)))
        });
        // The script may have caught the stop itself.
        if self.limit.is_over() {
            return Err(Error::Timeout);
        }
        answer
    }

    /// Runs what waits in promises. Say so after everything that may answer one.
    pub fn settle(&self) -> Result<()> {
        self.limit.begin();
        // A failed promise is the script's own matter, and it is told apart
        // from a script that never stops.
        while self.context.with(|ctx| ctx.drain_jobs().is_err()) {
            if self.limit.is_over() {
                return Err(Error::Timeout);
            }
        }
        if self.limit.is_over() {
            return Err(Error::Timeout);
        }
        Ok(())
    }
}

fn describe(_: &Ctx<'_>, error: rquickjs::CaughtError<'_>) -> String {
    match error {
        rquickjs::CaughtError::Exception(error) => error.message().unwrap_or_default(),
        rquickjs::CaughtError::Value(value) => value
            .as_string()
            .and_then(|text| text.to_string().ok())
            .unwrap_or_else(|| "unknown error".into()),
        rquickjs::CaughtError::Error(error) => error.to_string(),
    }
}

/// Text as JavaScript writes it, with quotes. Safe to put into code.
pub fn quote(text: &str) -> String {
    serde_json::to_string(text)
        .unwrap_or_else(|_| "\"\"".into())
        // These two end a line in old JavaScript.
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;

    fn small(memory: usize) -> Engine {
        Engine::with_limits(|_, _| {}, Duration::from_millis(200), memory).unwrap()
    }

    #[test]
    fn runs_code_and_hears_from_it() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let ear = heard.clone();
        let engine =
            Engine::new(move |channel, text| ear.borrow_mut().push((channel, text))).unwrap();
        assert_eq!(engine.run("1 + 1").unwrap(), "2");
        engine
            .run("Promise.resolve(5).then(v => sendMessage('a', 'v' + v)); 0")
            .unwrap();
        assert!(heard.borrow().is_empty());
        engine.settle().unwrap();
        assert_eq!(*heard.borrow(), [("a".into(), "v5".into())]);
        assert_eq!(
            engine.run("nothing.x"),
            Err(Error::Source("nothing is not defined".into()))
        );
        let odd = "a\"\\\n\u{2028}</b>ü";
        assert_eq!(engine.run(&quote(odd)).unwrap(), odd);
    }

    #[test]
    fn stops_what_never_ends() {
        for code in ["for(;;){}", "try { for(;;){} } catch (e) {}"] {
            assert_eq!(small(MEMORY).run(code), Err(Error::Timeout), "{code}");
        }
        let engine = small(MEMORY);
        engine
            .run("function f() { Promise.resolve().then(f) } f(); 0")
            .unwrap();
        assert_eq!(engine.settle(), Err(Error::Timeout));
    }

    #[test]
    fn survives_too_much_memory_and_depth() {
        let engine = small(16 << 20);
        assert!(
            engine
                .run("let a = []; for(;;) a.push('x'.repeat(1e6) + a.length)")
                .is_err()
        );
        assert!(
            small(MEMORY)
                .run("function f() { return f() + 1 } f()")
                .is_err()
        );
    }
}

//! Runs the optional extension engines, each in its own process.
//!
//! - [`CloudStream`] talks JSON lines over stdin and stdout.
//! - [`DartSources`] (Mangayomi sources written in Dart) does the same.
//! - [`Extensions`] (Aniyomi and Mihon) talks HTTP on this PC only, with a key.
//!
//! Calls block, so make them from a background thread. An engine stops when its
//! value is dropped.

mod cloudstream;
mod dart_sources;
mod extensions;
mod files;
mod java;
mod lines;
pub mod pack;

use std::{fmt, io, sync::OnceLock, time::Duration};

pub use cloudstream::CloudStream;
pub use dart_sources::DartSources;
pub use extensions::{Extensions, Kind};
pub use files::Programs;
pub use java::{Java, Needs};

static LOG: OnceLock<fn(&str, &str)> = OnceLock::new();

/// Passes on every line that CloudStream and the Dart helper print. The
/// extension engine writes `engine.log` in its data folder instead.
pub fn on_log(log: fn(engine: &str, line: &str)) {
    let _ = LOG.set(log);
}

pub(crate) fn log(engine: &str, line: &str) {
    if let Some(log) = LOG.get() {
        log(engine, line);
    }
}

#[derive(Debug)]
pub enum Error {
    /// The engine could not be started, with the reason.
    Start(String),
    /// The engine stopped, with the last lines it wrote.
    Stopped(String),
    /// No answer in time. One broken source must not hold up the app.
    Timeout(Duration),
    /// The extension or engine answered with an error.
    Failed { kind: String, message: String },
    /// The engine answered with something that makes no sense.
    Answer(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start(reason) => write!(f, "The engine did not start: {reason}"),
            Self::Stopped(output) => write!(f, "The engine stopped. {output}"),
            Self::Timeout(limit) => write!(f, "No answer within {} seconds", limit.as_secs()),
            Self::Failed { kind, message } => write!(f, "{kind}: {message}"),
            Self::Answer(reason) => write!(f, "The engine gave a wrong answer: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Start(error.to_string())
    }
}

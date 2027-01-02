//! Sources written in JavaScript, which run inside the app (task 14).
//!
//! Every source has its own engine and its own thread. A source that hangs, or
//! uses too much memory, is stopped alone. It can use the web and its settings,
//! and nothing else of the PC.

pub mod engine;
pub mod nuvio;
pub mod web;
pub mod zangetsu;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// It didn't answer in time.
    Timeout,
    /// The source doesn't have this function.
    Missing,
    /// What the source threw, or what it can't read.
    Source(String),
    /// A website wants to see a person first. The app opens a window for it.
    Check { url: String },
    /// The source was closed.
    Closed,
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => f.write_str("The source took too long"),
            Self::Missing => f.write_str("The source can't do this"),
            Self::Source(reason) => write!(f, "The source failed: {reason}"),
            Self::Check { url } => write!(f, "The website asks for a check first: {url}"),
            Self::Closed => f.write_str("The source was closed"),
        }
    }
}

impl std::error::Error for Error {}

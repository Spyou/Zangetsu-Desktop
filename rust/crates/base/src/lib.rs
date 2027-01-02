//! What every other part of the app builds on (task 10): the models, the
//! database, settings, web requests, the picture cache and the log's redaction.
//! Nothing here knows about the window.

pub mod answers;
pub mod connection;
#[cfg(feature = "fake")]
pub mod fake;
pub mod http;
pub mod models;
pub mod pictures;
pub mod proxy;
pub mod redact;
pub mod relay;
pub mod settings;
pub mod store;
pub mod titles;

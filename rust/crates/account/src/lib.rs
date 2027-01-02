//! The Zangetsu account (task 11): signing in, staying signed in, and PINs.
//! Calls that reach the server block, so make them from a background thread.

pub mod auth;
pub mod pin;
pub mod secrets;
pub mod server;

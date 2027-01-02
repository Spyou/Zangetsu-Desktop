//! The Zangetsu account (task 11): signing in, staying signed in, viewer
//! profiles and their PINs.
//! Calls that reach the server block, so make them from a background thread.

pub mod auth;
pub mod cloud;
pub mod links;
pub mod locks;
pub mod pictures;
pub mod pin;
pub mod profiles;
pub mod secrets;
pub mod server;

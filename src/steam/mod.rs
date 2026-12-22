//! Access to the running Steam client.

mod client;
mod native;

use std::fmt;

pub use client::SteamClient;
pub use native::{set_app_id, steam_root};

/// A failure worth showing to the user as is.
#[derive(Clone, Debug, PartialEq)]
pub struct SteamError(String);

impl SteamError {
    pub fn new(message: impl Into<String>) -> Self {
        SteamError(message.into())
    }
}

impl fmt::Display for SteamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SteamError {}

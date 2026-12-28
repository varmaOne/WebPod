//! WebPod core: everything that is not UI.
//!
//! Pods, settings, service adapters, isolated profiles, `.app` bundle
//! generation, icon encoding, signature verification and developer builds.
//! Pure Rust and filesystem only, so it is testable without AppKit.

pub mod bundle;
pub mod devmode;
pub mod icns;
pub mod icon_fit;
pub mod model;
pub mod profile;
pub mod services;
pub mod signing;
pub mod unread;

pub use model::{Paths, Pod, Settings, Store};
pub use services::{Catalog, Service};

pub const HUB_BUNDLE_ID: &str = "one.varma.webpod";
pub const REPO_URL: &str = "https://github.com/varmaOne/WebPod";

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error(e.to_string())
    }
}

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error(msg.into()))
}

#[cfg(test)]
pub(crate) fn test_paths() -> Paths {
    let root = std::env::temp_dir().join(format!("webpod-test-{}", uuid::Uuid::new_v4()));
    Paths { library: root.join("Library"), apps: root.join("Apps"), root }
}

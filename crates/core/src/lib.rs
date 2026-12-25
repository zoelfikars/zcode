//! zcode-core: logika inti harness (provider, sesi, instruksi, context).
//! Tidak bergantung pada UI sama sekali.

pub mod apitester;
pub mod ask;
pub mod browser;
pub mod chat;
pub mod context;
pub mod custom;
pub mod db;
pub mod compact;
pub mod error;
pub mod git;
pub mod gitview;
pub mod instructions;
pub mod mcp;
pub mod paste;
pub mod patch;
pub mod provider;
pub mod retry;
pub mod rewind;
pub mod secrets;
pub mod skills;
pub mod ssh;
pub mod subagent;
pub mod tools;
pub mod types;
pub mod web;
pub mod workspace;

pub use db::Core;
pub use error::{Error, Result};

#[allow(deprecated)]
pub fn init_tls() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

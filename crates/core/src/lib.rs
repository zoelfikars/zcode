//! zcode-core: logika inti harness (provider, sesi, instruksi, context).
//! Tidak bergantung pada UI sama sekali.

pub mod chat;
pub mod context;
pub mod db;
pub mod compact;
pub mod error;
pub mod git;
pub mod instructions;
pub mod provider;
pub mod secrets;
pub mod tools;
pub mod types;

pub use db::Core;
pub use error::{Error, Result};

//! spoolman-rs — drop-in Rust implementation of the Spoolman HTTP + WebSocket API.
//!
//! Target compatibility: Spoolman v0.27.1 (`Donkie/Spoolman` tag v0.27.1).

pub mod api;
pub mod catalogue;
pub mod config;
pub mod db;
pub mod error;
pub mod math;
pub mod models;
pub mod security;
pub mod state;
pub mod tags;
pub mod ws;

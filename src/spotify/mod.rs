//! Spotify integration: Soloist loopback protocol/supervision and official
//! Spotify Attribution branding. All Soloist process/WebSocket work runs on
//! the dedicated `pixamp-spotify` worker thread; UI threads share snapshots
//! through channels without tokio.

pub mod branding;
pub mod protocol;
pub mod service;
pub mod soloist;

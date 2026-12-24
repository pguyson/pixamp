//! Spotify integration: Soloist loopback protocol/supervision, OAuth PKCE
//! account credentials, and the blocking Web API client. All network work runs
//! on the dedicated `pixamp-spotify` worker thread; UI threads share snapshots
//! through channels without tokio.

pub mod auth;
pub mod branding;
pub mod protocol;
pub mod service;
pub mod soloist;
pub mod web;

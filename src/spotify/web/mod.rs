//! Blocking Spotify Web API module used only by the dedicated
//! `pixamp-spotify` worker thread.

mod api_mut;
mod api_read;
mod cache;
mod client;
mod model;

pub use client::WebClient;
pub use model::{
    ApiError, MusicKind, PlaylistDetail, Profile, SEARCH_QUERY_MAX, Scope, SearchTags, WebItem,
    WebPage, is_music_uri, rating_badge, search_query,
};

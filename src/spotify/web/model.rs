//! Web API item models, tolerant catalog parsing, and error notices.

use serde_json::Value;

/// Music-only Spotify entity types shown in Pixamp Browse/Library tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MusicKind {
    #[default]
    Track,
    Album,
    Artist,
    Playlist,
}

impl MusicKind {
    pub fn tab_label(self) -> &'static str {
        match self {
            Self::Track => "TRACKS",
            Self::Album => "ALBUMS",
            Self::Artist => "ARTISTS",
            Self::Playlist => "PLAYLISTS",
        }
    }

    pub fn singular_label(self) -> &'static str {
        match self {
            Self::Track => "TRACK",
            Self::Album => "ALBUM",
            Self::Artist => "ARTIST",
            Self::Playlist => "PLAYLIST",
        }
    }

    pub fn api_type(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Artist => "artist",
            Self::Playlist => "playlist",
        }
    }

    pub fn search_key(self) -> &'static str {
        match self {
            Self::Track => "tracks",
            Self::Album => "albums",
            Self::Artist => "artists",
            Self::Playlist => "playlists",
        }
    }

    pub fn uri_prefix(self) -> &'static str {
        match self {
            Self::Track => "spotify:track:",
            Self::Album => "spotify:album:",
            Self::Artist => "spotify:artist:",
            Self::Playlist => "spotify:playlist:",
        }
    }

    fn parse_kind(value: &Value, fallback: Self) -> Self {
        match value.get("type").and_then(Value::as_str) {
            Some("track") => Self::Track,
            Some("album") => Self::Album,
            Some("artist") => Self::Artist,
            Some("playlist") => Self::Playlist,
            _ => fallback,
        }
    }
}

/// A Browse/Library/Queue item converted from a Spotify Web API object.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WebItem {
    pub kind: MusicKind,
    pub uri: String,
    pub id: String,
    pub name: String,
    /// Artists for tracks/albums, genres for artists, owner for playlists.
    pub subtitle: String,
    pub cover_url: Option<String>,
    pub length_ms: Option<i64>,
    /// Spotify content-rating labels; `explicit` is included when Spotify flags it.
    pub ratings: Vec<String>,
    pub explicit: bool,
    pub description: Option<String>,
    pub owner_id: Option<String>,
    pub owner_name: Option<String>,
    pub public: Option<bool>,
    pub collaborative: bool,
    pub snapshot_id: Option<String>,
    /// Library saved/followed status from `/me/library/contains` or a Library read.
    pub saved: Option<bool>,
    /// Raw playlist position used for Remove/Move Up/Move Down mutations.
    pub playlist_index: Option<usize>,
}

impl WebItem {
    pub fn is_track_uri(&self) -> bool {
        self.uri.starts_with("spotify:track:")
    }

    pub fn is_music_uri(&self) -> bool {
        is_music_uri(&self.uri)
    }

    pub fn rating_badges(&self) -> Vec<String> {
        self.ratings
            .iter()
            .map(|label| rating_badge(label))
            .collect()
    }
}

/// Display a Spotify rating label without dropping other Spotify ratings.
pub fn rating_badge(label: &str) -> String {
    if label.eq_ignore_ascii_case("explicit") {
        "EXPLICIT".into()
    } else {
        label.to_ascii_uppercase().replace('_', " ")
    }
}

pub fn is_music_uri(uri: &str) -> bool {
    [
        MusicKind::Track,
        MusicKind::Album,
        MusicKind::Artist,
        MusicKind::Playlist,
    ]
    .iter()
    .any(|kind| uri.starts_with(kind.uri_prefix()))
}

/// One Web API list page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WebPage {
    pub items: Vec<WebItem>,
    pub has_next: bool,
}

/// Playlist detail plus one page of playlist items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistDetail {
    pub playlist: WebItem,
    pub snapshot_id: Option<String>,
    pub items: WebPage,
    /// Total raw playlist items reported by Spotify, when present.
    pub total_items: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub display_name: String,
}

/// Search filter buttons. Both Spotify tag filters are additive query tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchTags {
    pub new: bool,
    pub hipster: bool,
}

impl SearchTags {
    fn tokens(self) -> Vec<&'static str> {
        let mut tokens = Vec::new();
        if self.new {
            tokens.push("tag:new");
        }
        if self.hipster {
            tokens.push("tag:hipster");
        }
        tokens
    }
}

pub const SEARCH_QUERY_MAX: usize = 250;

/// Build the Spotify `q` value with ASCII query text and tag filters, capped at
/// Spotify's 250-character query limit. A tag alone is a valid query.
pub fn search_query(query: &str, tags: SearchTags) -> String {
    let base = query.trim();
    let tokens = tags.tokens();
    if tokens.is_empty() {
        return base.chars().take(SEARCH_QUERY_MAX).collect();
    }
    let suffix = tokens.join(" ");
    if base.is_empty() {
        return suffix.chars().take(SEARCH_QUERY_MAX).collect();
    }
    let available = SEARCH_QUERY_MAX.saturating_sub(suffix.chars().count() + 1);
    let base: String = base.chars().take(available).collect();
    if base.is_empty() {
        suffix.chars().take(SEARCH_QUERY_MAX).collect()
    } else {
        format!("{base} {suffix}")
    }
}

/// Endpoint scope keys for quota pause tracking and notices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Search,
    Library,
    Playlists,
    Catalog,
    Profile,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Library => "library",
            Self::Playlists => "playlists",
            Self::Catalog => "library",
            Self::Profile => "account",
        }
    }
}

/// A Web API failure ready to show as a Canvas Notice or drive Sign In Screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// Credentials were cleared (expired refresh token or `invalid_grant`);
    /// the UI returns to the Sign In Screen with this notice.
    AuthRevoked(String),
    /// Spotify quota (`QUOTA_EXCEEDED`) paused affected endpoints. No automatic
    /// retry; the notice persists and endpoints recover after Retry-After.
    Quota {
        scope: Scope,
        retry_after: Option<u64>,
        reason: String,
    },
    /// Playlist mutation snapshot conflict; callers fetch the latest snapshot
    /// and retry once, then show a persistent notice.
    SnapshotConflict,
    Notice(String),
}

impl ApiError {
    pub fn notice_text(&self) -> String {
        match self {
            Self::AuthRevoked(message) => message.clone(),
            Self::Quota {
                scope,
                retry_after,
                reason,
            } => {
                let retry = retry_after
                    .map(|seconds| format!("; Retry-After {seconds}s"))
                    .unwrap_or_else(|| "; try again later".to_string());
                format!("Spotify {} unavailable ({reason}){retry}", scope.label())
            }
            Self::SnapshotConflict => "Playlist changed; refresh the playlist".into(),
            Self::Notice(message) => message.clone(),
        }
    }

    pub fn is_auth_revoked(&self) -> bool {
        matches!(self, Self::AuthRevoked(_))
    }
}

fn preferred_image(images: Option<&Value>) -> Option<String> {
    let images = images.and_then(Value::as_array)?;
    let mut best: Option<(i64, String)> = None;
    for image in images {
        let Some(url) = image.get("url").and_then(Value::as_str) else {
            continue;
        };
        if url.is_empty() {
            continue;
        }
        let width = image.get("width").and_then(Value::as_i64).unwrap_or(0);
        let height = image.get("height").and_then(Value::as_i64).unwrap_or(0);
        let score = if width > 0 || height > 0 {
            (width - 300).abs() + (height - 300).abs()
        } else {
            1000
        };
        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score < *best_score)
        {
            best = Some((score, url.to_owned()));
        }
    }
    best.map(|(_, url)| url)
}

fn names_from_objects(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.get("name").and_then(Value::as_str))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

fn collect_content_ratings(value: Option<&Value>, ratings: &mut Vec<String>) {
    let Some(array) = value.and_then(Value::as_array) else {
        return;
    };
    for item in array {
        let label = match item {
            Value::String(label) => Some(label.clone()),
            Value::Object(object) => object
                .get("label")
                .or_else(|| object.get("name"))
                .or_else(|| object.get("type"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            _ => None,
        };
        if let Some(label) = label
            && !label.is_empty()
            && !ratings.iter().any(|existing| existing == &label)
        {
            ratings.push(label);
        }
    }
}

fn parse_ratings(value: &Value, explicit: bool) -> Vec<String> {
    let mut ratings = Vec::new();
    collect_content_ratings(value.get("content_ratings"), &mut ratings);
    collect_content_ratings(
        value
            .get("album")
            .and_then(|album| album.get("content_ratings")),
        &mut ratings,
    );
    collect_content_ratings(
        value.get("playback").and_then(|p| p.get("content_ratings")),
        &mut ratings,
    );
    if explicit && !ratings.iter().any(|r| r.eq_ignore_ascii_case("explicit")) {
        ratings.push("explicit".into());
    }
    ratings
}

/// Parse a Web API Track/Album/Artist/Playlist object. Missing decorations and
/// unknown fields are tolerated; an item with neither URI nor ID yields `None`.
pub(super) fn parse_item(kind: MusicKind, value: &Value) -> Option<WebItem> {
    let object = value.as_object()?;
    let uri = object
        .get("uri")
        .and_then(Value::as_str)
        .filter(|uri| !uri.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            let id = object.get("id").and_then(Value::as_str)?;
            Some(format!("{}{id}", kind.uri_prefix()))
        })?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| uri.rsplit(':').next().unwrap_or("").to_owned());
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let kind = MusicKind::parse_kind(value, kind);

    match kind {
        MusicKind::Track => {
            let album = object.get("album");
            let artists = names_from_objects(object.get("artists"));
            let subtitle = if artists.is_empty() {
                album
                    .and_then(|album| album.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            } else {
                artists.join(", ")
            };
            let images = album
                .and_then(|album| album.get("images"))
                .or_else(|| object.get("images"));
            let explicit = object
                .get("explicit")
                .and_then(Value::as_bool)
                .or_else(|| object.get("is_explicit").and_then(Value::as_bool))
                .unwrap_or(false);
            Some(WebItem {
                kind,
                uri,
                id,
                name,
                subtitle,
                cover_url: preferred_image(images),
                length_ms: object.get("duration_ms").and_then(Value::as_i64),
                ratings: parse_ratings(value, explicit),
                explicit,
                ..WebItem::default()
            })
        }
        MusicKind::Album => {
            let artists = names_from_objects(object.get("artists"));
            let explicit = object
                .get("is_explicit")
                .and_then(Value::as_bool)
                .or_else(|| object.get("explicit").and_then(Value::as_bool))
                .unwrap_or(false);
            Some(WebItem {
                kind,
                uri,
                id,
                name,
                subtitle: artists.join(", "),
                cover_url: preferred_image(object.get("images")),
                ratings: parse_ratings(value, explicit),
                explicit,
                ..WebItem::default()
            })
        }
        MusicKind::Artist => {
            let genres = object
                .get("genres")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            Some(WebItem {
                kind,
                uri,
                id,
                name,
                subtitle: genres,
                cover_url: preferred_image(object.get("images")),
                ..WebItem::default()
            })
        }
        MusicKind::Playlist => {
            let owner = object.get("owner");
            let owner_id = owner
                .and_then(|owner| owner.get("id"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            let owner_name = owner
                .and_then(|owner| owner.get("display_name"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            let description = object
                .get("description")
                .and_then(Value::as_str)
                .filter(|description| !description.is_empty())
                .map(str::to_owned);
            let subtitle = owner_name.clone().unwrap_or_else(|| "Playlist".into());
            Some(WebItem {
                kind,
                uri,
                id,
                name,
                subtitle,
                cover_url: preferred_image(object.get("images")),
                description,
                owner_id,
                owner_name,
                public: object.get("public").and_then(Value::as_bool),
                collaborative: object
                    .get("collaborative")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                snapshot_id: object
                    .get("snapshot_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                ..WebItem::default()
            })
        }
    }
}

/// Unwrap a playlist item entry: newer `/items` entries may wrap a track under
/// `item` or `track`; older simplified entries contain the track directly.
pub(super) fn unwrap_playlist_entry(value: &Value) -> &Value {
    if let Some(item) = value.get("item").filter(|item| item.is_object()) {
        item
    } else if let Some(track) = value.get("track").filter(|track| track.is_object()) {
        track
    } else {
        value
    }
}

pub(super) fn parse_collection(
    items: Option<&Vec<Value>>,
    kind: MusicKind,
    wrap_track_album: bool,
) -> Vec<WebItem> {
    let Some(array) = items else {
        return Vec::new();
    };
    array
        .iter()
        .filter_map(|entry| {
            if wrap_track_album {
                match kind {
                    MusicKind::Track => entry.get("track").and_then(|v| parse_item(kind, v)),
                    MusicKind::Album => entry.get("album").and_then(|v| parse_item(kind, v)),
                    _ => parse_item(kind, entry),
                }
            } else {
                parse_item(kind, entry)
            }
        })
        .collect()
}

pub(super) fn parse_playlist_items(items: Option<&Vec<Value>>, offset: usize) -> Vec<WebItem> {
    items
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(raw_index, entry)| {
            parse_item(MusicKind::Track, unwrap_playlist_entry(entry)).map(|mut item| {
                item.playlist_index = Some(offset + raw_index);
                item
            })
        })
        .collect()
}

/// Parse playlist response metadata, preserving snapshot/public/collaborative.
pub(super) fn parse_playlist(value: &Value) -> Option<WebItem> {
    parse_item(MusicKind::Playlist, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_query_caps_and_appends_tag_filters() {
        assert_eq!(search_query("love", SearchTags::default()), "love");
        assert_eq!(
            search_query(
                "love",
                SearchTags {
                    new: true,
                    hipster: false
                }
            ),
            "love tag:new"
        );
        assert_eq!(
            search_query(
                "",
                SearchTags {
                    new: false,
                    hipster: true
                }
            ),
            "tag:hipster"
        );
        assert_eq!(
            search_query(
                "love",
                SearchTags {
                    new: true,
                    hipster: true
                }
            ),
            "love tag:new tag:hipster"
        );
        let long = "a".repeat(400);
        assert_eq!(
            search_query(&long, SearchTags::default()).chars().count(),
            SEARCH_QUERY_MAX
        );
        let tagged = search_query(
            &long,
            SearchTags {
                new: true,
                hipster: true,
            },
        );
        assert!(tagged.chars().count() <= SEARCH_QUERY_MAX);
        assert!(tagged.ends_with("tag:new tag:hipster"));
    }

    #[test]
    fn preferred_image_chooses_the_default_300px_cover() {
        let images = serde_json::json!([
            {"url": "https://cdn/640", "width": 640, "height": 640},
            {"url": "https://cdn/300", "width": 300, "height": 300},
            {"url": "https://cdn/64", "width": 64, "height": 64}
        ]);
        assert_eq!(
            preferred_image(Some(&images)),
            Some("https://cdn/300".into())
        );
    }

    #[test]
    fn track_parse_preserves_explicit_and_other_rating_labels() {
        let value = serde_json::json!({
            "uri": "spotify:track:t1", "id": "t1", "name": "Song", "type": "track",
            "duration_ms": 245000, "explicit": true,
            "artists": [{"name": "Artist"}],
            "album": {
                "name": "Album",
                "images": [
                    {"url": "https://cdn/640", "width": 640, "height": 640},
                    {"url": "https://cdn/300", "width": 300, "height": 300}
                ],
                "content_ratings": [{"label": "south_korea_19"}]
            }
        });
        let item = parse_item(MusicKind::Track, &value).unwrap();
        assert_eq!(item.name, "Song");
        assert_eq!(item.subtitle, "Artist");
        assert_eq!(item.cover_url.as_deref(), Some("https://cdn/300"));
        assert_eq!(item.length_ms, Some(245000));
        assert!(item.explicit);
        assert_eq!(item.ratings, vec!["south_korea_19", "explicit"]);
        assert_eq!(item.rating_badges(), vec!["SOUTH KOREA 19", "EXPLICIT"]);
    }

    #[test]
    fn album_artist_and_playlist_fields_are_tolerated() {
        let album = parse_item(
            MusicKind::Album,
            &serde_json::json!({
                "uri": "spotify:album:a1", "id": "a1", "name": "Album",
                "artists": [{"name": "One"}, {"name": "Two"}],
                "images": [{"url": "https://cdn/300", "width": 300, "height": 300}],
                "is_explicit": true
            }),
        )
        .unwrap();
        assert_eq!(album.subtitle, "One, Two");
        assert!(album.explicit);

        let artist = parse_item(
            MusicKind::Artist,
            &serde_json::json!({
                "uri": "spotify:artist:ar1", "id": "ar1", "name": "Artist",
                "genres": ["indie", "rock"],
                "images": [{"url": "https://cdn/300", "width": 300, "height": 300}]
            }),
        )
        .unwrap();
        assert_eq!(artist.subtitle, "indie, rock");

        let playlist = parse_playlist(&serde_json::json!({
            "uri": "spotify:playlist:p1", "id": "p1", "name": "List",
            "owner": {"id": "me", "display_name": "Me"},
            "description": "Desc", "public": false, "collaborative": true,
            "snapshot_id": "snap", "images": [{"url": "https://cdn/300", "width": 300, "height": 300}]
        }))
        .unwrap();
        assert_eq!(playlist.subtitle, "Me");
        assert_eq!(playlist.description.as_deref(), Some("Desc"));
        assert_eq!(playlist.owner_id.as_deref(), Some("me"));
        assert_eq!(playlist.owner_name.as_deref(), Some("Me"));
        assert_eq!(playlist.public, Some(false));
        assert!(playlist.collaborative);
        assert_eq!(playlist.snapshot_id.as_deref(), Some("snap"));
    }

    #[test]
    fn playlist_item_entries_unwrap_item_track_and_direct_shapes() {
        let entries = vec![
            serde_json::json!({"added_at": "now", "item": {"uri": "spotify:track:t1", "name": "One"}}),
            serde_json::json!({"track": {"uri": "spotify:track:t2", "name": "Two"}}),
            serde_json::json!({"uri": "spotify:track:t3", "name": "Three"}),
        ];
        let items = parse_playlist_items(Some(&entries), 0);
        assert_eq!(
            items.iter().map(|i| i.playlist_index).collect::<Vec<_>>(),
            vec![Some(0), Some(1), Some(2),]
        );
        assert_eq!(
            items.iter().map(|i| i.uri.as_str()).collect::<Vec<_>>(),
            vec!["spotify:track:t1", "spotify:track:t2", "spotify:track:t3",]
        );
        assert_eq!(items[0].kind, MusicKind::Track);
    }

    #[test]
    fn library_collection_wrappers_and_unknown_items_tolerate_missing_fields() {
        let tracks = vec![
            serde_json::json!({"track": {"uri": "spotify:track:t1", "name": "One"}}),
            serde_json::json!({"track": {"unknown": true}}),
            serde_json::json!({"track": {"uri": "spotify:track:t2", "name": "Two"}}),
        ];
        assert_eq!(
            parse_collection(Some(&tracks), MusicKind::Track, true).len(),
            2
        );
        let albums = vec![serde_json::json!({"album": {"uri": "spotify:album:a1", "name": "A"}})];
        assert_eq!(
            parse_collection(Some(&albums), MusicKind::Album, true)[0].kind,
            MusicKind::Album
        );
    }

    #[test]
    fn music_uri_filter_keeps_only_tracks_albums_artists_playlists() {
        let uris = vec![
            "spotify:track:t".to_owned(),
            "spotify:album:a".to_owned(),
            "spotify:artist:ar".to_owned(),
            "spotify:playlist:p".to_owned(),
            "spotify:episode:e".to_owned(),
            "spotify:show:s".to_owned(),
            "spotify:audiobook:b".to_owned(),
            "spotify:user:u".to_owned(),
        ];
        assert!(!is_music_uri("spotify:episode:e"));
        assert_eq!(
            uris.into_iter()
                .filter(|uri| is_music_uri(uri))
                .collect::<Vec<_>>(),
            vec![
                "spotify:track:t",
                "spotify:album:a",
                "spotify:artist:ar",
                "spotify:playlist:p",
            ]
        );
    }

    #[test]
    fn api_error_notices_name_scope_and_auth_revocation() {
        let quota = ApiError::Quota {
            scope: Scope::Search,
            retry_after: Some(30),
            reason: "QUOTA_EXCEEDED".into(),
        };
        assert!(quota.notice_text().contains("search unavailable"));
        assert!(quota.notice_text().contains("Retry-After 30s"));
        let revoked = ApiError::AuthRevoked("Spotify sign-in expired; sign in again".into());
        assert!(revoked.is_auth_revoked());
        assert!(ApiError::SnapshotConflict.notice_text().contains("refresh"));
    }
}

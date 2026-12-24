//! Web API mutations: unified Library save/remove/contains, playlist create/
//! edit, item append/remove/reorder/clear, snapshot conflict handling.

use serde_json::{Map, Value, json};

use super::client::{HttpMethod, WebClient};
use super::model::{ApiError, Scope, WebItem, is_music_uri, parse_playlist};

fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{byte:02X}"));
        }
    }
    encoded
}

fn chunks_max<T>(slice: &[T], max: usize) -> Vec<&[T]> {
    if slice.is_empty() || max == 0 {
        Vec::new()
    } else {
        slice.chunks(max).collect()
    }
}

/// Music-only Library mutation URIs: tracks, albums, artists, playlists only;
/// deduplicated preserving order. Shows/episodes/audiobooks/users are omitted.
fn music_uris(uris: &[String]) -> Vec<String> {
    let mut filtered = Vec::with_capacity(uris.len());
    for uri in uris {
        if is_music_uri(uri) && !filtered.iter().any(|existing| existing == uri) {
            filtered.push(uri.clone());
        }
    }
    filtered
}

fn snapshot_from_response(value: &Value) -> Option<String> {
    value
        .get("snapshot_id")
        .and_then(Value::as_str)
        .filter(|snapshot| !snapshot.is_empty())
        .map(str::to_owned)
}

fn playlist_create_body(name: &str, description: &str, public: bool, collaborative: bool) -> Value {
    let mut body = Map::new();
    body.insert("name".into(), json!(name.trim()));
    body.insert("public".into(), json!(public));
    body.insert("collaborative".into(), json!(collaborative));
    let description = description.trim();
    if !description.is_empty() {
        body.insert("description".into(), json!(description));
    }
    Value::Object(body)
}

fn playlist_edit_body(
    name: &str,
    description: &str,
    public: Option<bool>,
    collaborative: Option<bool>,
) -> Value {
    let mut body = Map::new();
    body.insert("name".into(), json!(name.trim()));
    let description = description.trim();
    if !description.is_empty() {
        body.insert("description".into(), json!(description));
    }
    if let Some(public) = public {
        body.insert("public".into(), json!(public));
    }
    if let Some(collaborative) = collaborative {
        body.insert("collaborative".into(), json!(collaborative));
    }
    Value::Object(body)
}

fn playlist_add_body(uri: &str) -> Value {
    json!({"uris": [uri]})
}

fn playlist_remove_body(uri: &str, snapshot_id: &str) -> Value {
    json!({"items": [{"uri": uri}], "snapshot_id": snapshot_id})
}

fn playlist_reorder_body(range_start: u32, insert_before: u32, snapshot_id: &str) -> Value {
    json!({
        "range_start": range_start,
        "insert_before": insert_before,
        "range_length": 1,
        "snapshot_id": snapshot_id
    })
}

fn playlist_clear_body() -> Value {
    json!({"uris": []})
}

/// One-step Move Up/Down reorder range for a playlist item at `index` among
/// `total_items`. `insert_before` is the position before which the moved item
/// is inserted; moving down past the current last item inserts before index
/// `total_items` (after the last item).
pub(super) fn move_range(index: usize, total_items: usize, up: bool) -> Option<(u32, u32)> {
    if up {
        if index == 0 || index >= total_items {
            None
        } else {
            Some((index as u32, index as u32 - 1))
        }
    } else if index + 1 >= total_items {
        None
    } else {
        Some((index as u32, (index + 2) as u32))
    }
}

impl WebClient {
    /// Query unified Library contains endpoint in chunks of Spotify's 40-URI
    /// maximum. Flags preserve request order and cover music URI types.
    pub fn library_contains(&mut self, uris: &[String]) -> Result<Vec<bool>, ApiError> {
        if uris.is_empty() {
            return Ok(Vec::new());
        }
        let mut flags = Vec::with_capacity(uris.len());
        for chunk in chunks_max(uris, 40) {
            let params = vec![("uris", chunk.join(","))];
            let response = self.get_json(Scope::Library, "/me/library/contains", &params)?;
            let Some(array) = response.as_array() else {
                return Err(ApiError::Notice(
                    "Spotify library response could not be read".into(),
                ));
            };
            for index in 0..chunk.len() {
                flags.push(array.get(index).and_then(Value::as_bool).unwrap_or(false));
            }
        }
        Ok(flags)
    }

    /// Save/follow Library items via unified `/me/library` (batch chunks of 40
    /// URIs, music-only tracks/albums/artists/playlists). Additive save and
    /// artist Follow callers send immediately without confirmation.
    pub fn save_library(&mut self, uris: &[String]) -> Result<(), ApiError> {
        self.library_mutation(HttpMethod::Put, uris)
    }

    /// Remove/unfollow Library items via unified `/me/library` (batch chunks of
    /// 40 URIs, music-only). Destructive confirmation is enforced by UI callers.
    pub fn remove_library(&mut self, uris: &[String]) -> Result<(), ApiError> {
        self.library_mutation(HttpMethod::Delete, uris)
    }

    fn library_mutation(&mut self, method: HttpMethod, uris: &[String]) -> Result<(), ApiError> {
        let music = music_uris(uris);
        let mut result = Ok(());
        for chunk in chunks_max(&music, 40) {
            let params = vec![("uris", chunk.join(","))];
            let mut conflict_retried = false;
            let chunk_result = loop {
                match self.request_json(method, Scope::Library, "/me/library", &params, None) {
                    Ok(_) => break Ok(()),
                    Err(ApiError::SnapshotConflict) => {
                        if conflict_retried {
                            break Err(ApiError::Notice(
                                "Playlist changed again; refresh the playlist and try again".into(),
                            ));
                        }
                        conflict_retried = true;
                    }
                    Err(error) => break Err(error),
                }
            };
            if let Err(error) = chunk_result {
                result = Err(error);
                break;
            }
        }
        self.cache.clear();
        result
    }

    /// Create a playlist (POST /me/playlists). Pixamp sends private/public and
    /// collaborative flags as chosen by the editor; name is required and blank
    /// description is omitted. Server validates public/collaborative constraints.
    pub fn create_playlist(
        &mut self,
        name: &str,
        description: &str,
        public: bool,
        collaborative: bool,
    ) -> Result<WebItem, ApiError> {
        if name.trim().is_empty() {
            return Err(ApiError::Notice("Playlist name is required".into()));
        }
        let body = playlist_create_body(name, description, public, collaborative);
        let mut conflict_retried = false;
        let response = loop {
            match self.request_json(
                HttpMethod::Post,
                Scope::Playlists,
                "/me/playlists",
                &[],
                Some(&body),
            ) {
                Ok(value) => break value,
                Err(ApiError::SnapshotConflict) if !conflict_retried => {
                    conflict_retried = true;
                }
                Err(ApiError::SnapshotConflict) => {
                    self.cache.clear();
                    return Err(ApiError::Notice(
                        "Playlist changed again; refresh the playlist and try again".into(),
                    ));
                }
                Err(error) => {
                    self.cache.clear();
                    return Err(error);
                }
            }
        };
        self.cache.clear();
        let mut item = parse_playlist(&response).ok_or_else(|| {
            ApiError::Notice("Spotify playlist response could not be read".into())
        })?;
        item.saved = Some(true);
        Ok(item)
    }

    /// Edit an owned playlist (PUT /playlists/{id}). Name is required; blank
    /// description is omitted; optional public/collaborative changes are sent
    /// only when chosen. Owner-only server validation surfaces HTTP 403 Notice.
    pub fn edit_playlist(
        &mut self,
        playlist_id: &str,
        name: &str,
        description: &str,
        public: Option<bool>,
        collaborative: Option<bool>,
    ) -> Result<Option<String>, ApiError> {
        if playlist_id.is_empty() {
            return Err(ApiError::Notice("Playlist ID is required".into()));
        }
        if name.trim().is_empty() {
            return Err(ApiError::Notice("Playlist name is required".into()));
        }
        let body = playlist_edit_body(name, description, public, collaborative);
        let path = format!("/playlists/{}", percent_encode(playlist_id));
        let mut conflict_retried = false;
        let response = loop {
            match self.request_json(HttpMethod::Put, Scope::Playlists, &path, &[], Some(&body)) {
                Ok(value) => break value,
                Err(ApiError::SnapshotConflict) if !conflict_retried => {
                    conflict_retried = true;
                    if self.fetch_playlist_snapshot(playlist_id)?.is_none() {
                        self.cache.clear();
                        return Err(ApiError::Notice(
                            "Playlist snapshot unavailable; refresh the playlist".into(),
                        ));
                    }
                }
                Err(ApiError::SnapshotConflict) => {
                    self.cache.clear();
                    return Err(ApiError::Notice(
                        "Playlist changed again; refresh the playlist and try again".into(),
                    ));
                }
                Err(error) => {
                    self.cache.clear();
                    return Err(error);
                }
            }
        };
        self.cache.clear();
        Ok(snapshot_from_response(&response))
    }

    /// Append one track URI to the end of a playlist (POST /playlists/{id}/items,
    /// body `{"uris":[...]}` with position omitted). Returns new snapshot ID.
    pub fn playlist_add_item(
        &mut self,
        playlist_id: &str,
        uri: &str,
    ) -> Result<Option<String>, ApiError> {
        if playlist_id.is_empty() {
            return Err(ApiError::Notice("Playlist ID is required".into()));
        }
        if !uri.starts_with("spotify:track:") {
            return Err(ApiError::Notice(
                "Only Spotify track URIs can be added to playlists".into(),
            ));
        }
        let path = format!("/playlists/{}/items", percent_encode(playlist_id));
        let body = playlist_add_body(uri);
        let mut conflict_retried = false;
        let response = loop {
            match self.request_json(HttpMethod::Post, Scope::Playlists, &path, &[], Some(&body)) {
                Ok(value) => break value,
                Err(ApiError::SnapshotConflict) if !conflict_retried => {
                    conflict_retried = true;
                    if self.fetch_playlist_snapshot(playlist_id)?.is_none() {
                        self.cache.clear();
                        return Err(ApiError::Notice(
                            "Playlist snapshot unavailable; refresh the playlist".into(),
                        ));
                    }
                }
                Err(ApiError::SnapshotConflict) => {
                    self.cache.clear();
                    return Err(ApiError::Notice(
                        "Playlist changed again; refresh the playlist and try again".into(),
                    ));
                }
                Err(error) => {
                    self.cache.clear();
                    return Err(error);
                }
            }
        };
        self.cache.clear();
        Ok(snapshot_from_response(&response))
    }

    /// Remove one playlist item (DELETE /playlists/{id}/items with
    /// `items: [{"uri":...}]` and snapshot_id). Stale snapshot conflicts fetch the
    /// latest snapshot and retry once; a second conflict is a persistent Notice.
    pub fn playlist_remove_item(
        &mut self,
        playlist_id: &str,
        uri: &str,
        snapshot_id: Option<&str>,
    ) -> Result<Option<String>, ApiError> {
        if playlist_id.is_empty() {
            return Err(ApiError::Notice("Playlist ID is required".into()));
        }
        if uri.is_empty() {
            return Err(ApiError::Notice("Playlist item URI is required".into()));
        }
        let path = format!("/playlists/{}/items", percent_encode(playlist_id));
        let mut snapshot = match snapshot_id.filter(|snapshot| !snapshot.is_empty()) {
            Some(snapshot) => snapshot.to_owned(),
            None => match self.fetch_playlist_snapshot(playlist_id)? {
                Some(snapshot) => snapshot,
                None => {
                    self.cache.clear();
                    return Err(ApiError::Notice(
                        "Playlist snapshot unavailable; refresh the playlist".into(),
                    ));
                }
            },
        };
        let mut conflict_retried = false;
        let response = loop {
            let body = playlist_remove_body(uri, &snapshot);
            match self.request_json(
                HttpMethod::Delete,
                Scope::Playlists,
                &path,
                &[],
                Some(&body),
            ) {
                Ok(value) => break value,
                Err(ApiError::SnapshotConflict) if !conflict_retried => {
                    conflict_retried = true;
                    snapshot = match self.fetch_playlist_snapshot(playlist_id)? {
                        Some(snapshot) => snapshot,
                        None => {
                            self.cache.clear();
                            return Err(ApiError::Notice(
                                "Playlist snapshot unavailable; refresh the playlist".into(),
                            ));
                        }
                    };
                }
                Err(ApiError::SnapshotConflict) => {
                    self.cache.clear();
                    return Err(ApiError::Notice(
                        "Playlist changed again; refresh the playlist and try again".into(),
                    ));
                }
                Err(error) => {
                    self.cache.clear();
                    return Err(error);
                }
            }
        };
        self.cache.clear();
        Ok(snapshot_from_response(&response))
    }

    /// Move one playlist item up or down one position using PUT
    /// `/playlists/{id}/items` reorder fields (`range_start`, `insert_before`,
    /// `range_length: 1`, `snapshot_id`). Retries a stale snapshot conflict once
    /// with the latest snapshot fetched from Spotify.
    pub fn playlist_move_item(
        &mut self,
        playlist_id: &str,
        index: usize,
        total_items: usize,
        up: bool,
        snapshot_id: Option<&str>,
    ) -> Result<Option<String>, ApiError> {
        if playlist_id.is_empty() {
            return Err(ApiError::Notice("Playlist ID is required".into()));
        }
        let Some((range_start, insert_before)) = move_range(index, total_items, up) else {
            return Ok(None);
        };
        let path = format!("/playlists/{}/items", percent_encode(playlist_id));
        let mut snapshot = match snapshot_id.filter(|snapshot| !snapshot.is_empty()) {
            Some(snapshot) => snapshot.to_owned(),
            None => match self.fetch_playlist_snapshot(playlist_id)? {
                Some(snapshot) => snapshot,
                None => {
                    self.cache.clear();
                    return Err(ApiError::Notice(
                        "Playlist snapshot unavailable; refresh the playlist".into(),
                    ));
                }
            },
        };
        let mut conflict_retried = false;
        let response = loop {
            let body = playlist_reorder_body(range_start, insert_before, &snapshot);
            match self.request_json(HttpMethod::Put, Scope::Playlists, &path, &[], Some(&body)) {
                Ok(value) => break value,
                Err(ApiError::SnapshotConflict) if !conflict_retried => {
                    conflict_retried = true;
                    snapshot = match self.fetch_playlist_snapshot(playlist_id)? {
                        Some(snapshot) => snapshot,
                        None => {
                            self.cache.clear();
                            return Err(ApiError::Notice(
                                "Playlist snapshot unavailable; refresh the playlist".into(),
                            ));
                        }
                    };
                }
                Err(ApiError::SnapshotConflict) => {
                    self.cache.clear();
                    return Err(ApiError::Notice(
                        "Playlist changed again; refresh the playlist and try again".into(),
                    ));
                }
                Err(error) => {
                    self.cache.clear();
                    return Err(error);
                }
            }
        };
        self.cache.clear();
        Ok(snapshot_from_response(&response))
    }

    /// Clear a playlist by replacing its items with an empty URI list (PUT
    /// `/playlists/{id}/items`, body `{"uris":[]}`). Confirmation is enforced by
    /// UI callers. A snapshot conflict retries once after refreshing the snapshot.
    pub fn playlist_clear_items(&mut self, playlist_id: &str) -> Result<Option<String>, ApiError> {
        if playlist_id.is_empty() {
            return Err(ApiError::Notice("Playlist ID is required".into()));
        }
        let path = format!("/playlists/{}/items", percent_encode(playlist_id));
        let body = playlist_clear_body();
        let mut conflict_retried = false;
        let response = loop {
            match self.request_json(HttpMethod::Put, Scope::Playlists, &path, &[], Some(&body)) {
                Ok(value) => break value,
                Err(ApiError::SnapshotConflict) if !conflict_retried => {
                    conflict_retried = true;
                    if self.fetch_playlist_snapshot(playlist_id)?.is_none() {
                        self.cache.clear();
                        return Err(ApiError::Notice(
                            "Playlist snapshot unavailable; refresh the playlist".into(),
                        ));
                    }
                }
                Err(ApiError::SnapshotConflict) => {
                    self.cache.clear();
                    return Err(ApiError::Notice(
                        "Playlist changed again; refresh the playlist and try again".into(),
                    ));
                }
                Err(error) => {
                    self.cache.clear();
                    return Err(error);
                }
            }
        };
        self.cache.clear();
        Ok(snapshot_from_response(&response))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_respect_40_uri_boundary() {
        assert_eq!(chunks_max(&Vec::<String>::new(), 40).len(), 0);
        let forty = vec![String::new(); 40];
        assert_eq!(chunks_max(&forty, 40).len(), 1);
        let forty_one = vec![String::new(); 41];
        let chunks = chunks_max(&forty_one, 40);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].len(), 40);
        assert_eq!(chunks[1].len(), 1);
    }

    #[test]
    fn music_uri_filter_dedups_and_omits_non_music_types() {
        let uris = vec![
            "spotify:track:t".to_owned(),
            "spotify:episode:e".to_owned(),
            "spotify:album:a".to_owned(),
            "spotify:artist:ar".to_owned(),
            "spotify:show:s".to_owned(),
            "spotify:playlist:p".to_owned(),
            "spotify:track:t".to_owned(),
            "spotify:audiobook:b".to_owned(),
            "spotify:user:u".to_owned(),
        ];
        assert_eq!(
            music_uris(&uris),
            vec![
                "spotify:track:t",
                "spotify:album:a",
                "spotify:artist:ar",
                "spotify:playlist:p",
            ]
        );
    }

    #[test]
    fn playlist_create_and_edit_bodies_require_name_omit_blank_description() {
        assert_eq!(
            playlist_create_body("  My List  ", "   ", false, false),
            json!({"name": "My List", "public": false, "collaborative": false})
        );
        assert_eq!(
            playlist_create_body("List", " Desc ", false, true),
            json!({"name": "List", "public": false, "collaborative": true, "description": "Desc"})
        );
        assert_eq!(
            playlist_edit_body("Name", "", None, None),
            json!({"name": "Name"})
        );
        assert_eq!(
            playlist_edit_body("Name", "Desc", Some(true), Some(false)),
            json!({"name": "Name", "description": "Desc", "public": true, "collaborative": false})
        );
    }

    #[test]
    fn playlist_item_bodies_match_spotify_schemas() {
        assert_eq!(
            playlist_add_body("spotify:track:t1"),
            json!({"uris": ["spotify:track:t1"]})
        );
        assert_eq!(
            playlist_remove_body("spotify:track:t1", "snap-1"),
            json!({"items": [{"uri": "spotify:track:t1"}], "snapshot_id": "snap-1"})
        );
        assert_eq!(
            playlist_reorder_body(2, 1, "snap-1"),
            json!({
                "range_start": 2,
                "insert_before": 1,
                "range_length": 1,
                "snapshot_id": "snap-1"
            })
        );
        assert_eq!(playlist_clear_body(), json!({"uris": []}));
        assert_eq!(playlist_add_body("spotify:track:t1").get("position"), None);
    }

    #[test]
    fn one_step_move_range_stays_within_playlist_and_inserts_before_next() {
        assert_eq!(move_range(0, 3, true), None);
        assert_eq!(move_range(1, 3, true), Some((1, 0)));
        assert_eq!(move_range(2, 3, true), Some((2, 1)));
        assert_eq!(move_range(3, 3, true), None);
        assert_eq!(move_range(0, 3, false), Some((0, 2)));
        assert_eq!(move_range(1, 3, false), Some((1, 3)));
        assert_eq!(move_range(2, 3, false), None);
        assert_eq!(move_range(0, 1, false), None);
        assert_eq!(move_range(8, 10, true), Some((8, 7)));
        assert_eq!(move_range(8, 10, false), Some((8, 10)));
        assert_eq!(move_range(9, 10, false), None);
    }

    #[test]
    fn snapshot_and_conflict_notice_remain_persistent() {
        assert_eq!(
            snapshot_from_response(&json!({"snapshot_id": "s"})),
            Some("s".into())
        );
        assert_eq!(snapshot_from_response(&json!({"snapshot_id": ""})), None);
        assert_eq!(snapshot_from_response(&json!({})), None);
        let notice = ApiError::SnapshotConflict.notice_text();
        assert!(notice.contains("refresh"));
    }
}

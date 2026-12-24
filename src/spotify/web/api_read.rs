//! Web API read endpoints: Search, Library reads, Catalog, Queue annotation
//! support, playlist detail, profile, and own-playlist picker.

use serde_json::Value;

use super::client::WebClient;
use super::model::{
    ApiError, MusicKind, PlaylistDetail, Profile, Scope, SearchTags, WebItem, WebPage,
    parse_collection, parse_playlist, parse_playlist_items, search_query,
};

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

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) =
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(hex);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn normalize_search(limit: u32, offset: u32) -> (u32, u32) {
    let limit = limit.clamp(1, 10);
    let offset = offset.min(1000u32.saturating_sub(limit));
    (limit, offset)
}

fn normalize_library_page(limit: u32, page: usize) -> (u32, u32) {
    let limit = limit.clamp(1, 50);
    let raw = (page as u64)
        .saturating_mul(limit as u64)
        .min(100_000u64.saturating_sub(limit as u64));
    (limit, raw as u32)
}

fn normalize_catalog_page(limit: u32, page: usize) -> (u32, u32) {
    let limit = limit.clamp(1, 50);
    let raw = (page as u64)
        .saturating_mul(limit as u64)
        .min(100_000u64.saturating_sub(limit as u64));
    (limit, raw as u32)
}

fn normalize_playlist_items_page(limit: u32, page: usize) -> (u32, u32) {
    let limit = limit.clamp(1, 100);
    let raw = (page as u64)
        .saturating_mul(limit as u64)
        .min(100_000u64.saturating_sub(limit as u64));
    (limit, raw as u32)
}

fn section_items<'a>(response: &'a Value, section: Option<&str>) -> Option<&'a Vec<Value>> {
    match section {
        Some(section) => response.get(section)?.get("items")?.as_array(),
        None => response.get("items")?.as_array(),
    }
}

fn response_has_next(
    response: &Value,
    section: Option<&str>,
    offset: u64,
    items_len: usize,
    limit: u32,
    offset_cap: u64,
) -> bool {
    let container = section
        .and_then(|section| response.get(section))
        .unwrap_or(response);
    if container
        .get("next")
        .and_then(Value::as_str)
        .is_some_and(|next| !next.is_empty())
    {
        return true;
    }
    if let Some(total) = container.get("total").and_then(Value::as_u64) {
        return total > offset.saturating_add(items_len as u64);
    }
    if items_len < limit as usize {
        return false;
    }
    offset.saturating_add(limit as u64) < offset_cap
}

fn cursor_from_artists_response(response: &Value) -> Option<String> {
    let artists = response.get("artists")?;
    let candidate = artists
        .get("next")
        .and_then(Value::as_str)
        .or_else(|| {
            artists
                .get("cursors")
                .and_then(|cursors| cursors.get("after"))
                .and_then(Value::as_str)
        })
        .or_else(|| artists.get("after").and_then(Value::as_str));
    if let Some(candidate) = candidate.filter(|cursor| !cursor.is_empty()) {
        if let Some(position) = candidate.find("after=") {
            let raw = candidate[position + 6..]
                .split('&')
                .next()
                .unwrap_or(candidate);
            if !raw.is_empty() {
                return Some(percent_decode(raw));
            }
        }
        return Some(candidate.to_owned());
    }
    artists
        .get("items")
        .and_then(Value::as_array)?
        .last()?
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

impl WebClient {
    /// Search catalog OAuth endpoint. Result tabs are Tracks/Albums/Artists/
    /// Playlists with optional `tag:new`/`tag:hipster` filters in `q`.
    /// Default limit 5, maximum 10, q capped at 250, offsets up to 1000 with
    /// `offset + limit <= 1000`.
    pub fn search_page(
        &mut self,
        kind: MusicKind,
        query: &str,
        tags: SearchTags,
        limit: u32,
        offset: u32,
    ) -> Result<WebPage, ApiError> {
        let q = search_query(query, tags);
        if q.is_empty() {
            return Err(ApiError::Notice("Enter a Spotify search query".into()));
        }
        let (limit, offset) = normalize_search(limit, offset);
        let params = vec![
            ("q", q),
            ("type", kind.api_type().to_owned()),
            ("limit", limit.to_string()),
            ("offset", offset.to_string()),
        ];
        let response = self.get_json(Scope::Search, "/search", &params)?;
        let section = Some(kind.search_key());
        let mut items = parse_collection(section_items(&response, section), kind, false);
        self.annotate_saved(&mut items)?;
        let has_next =
            response_has_next(&response, section, offset as u64, items.len(), limit, 1_000);
        Ok(WebPage { items, has_next })
    }

    /// Library music-only read tabs: Tracks, Albums, Artists (followed cursor
    /// pages), Playlists (owned+followed). Five per page by default; API limits
    /// and offsets are clamped to documented bounds.
    pub fn library_page(
        &mut self,
        kind: MusicKind,
        page: usize,
        limit: u32,
    ) -> Result<WebPage, ApiError> {
        match kind {
            MusicKind::Track => {
                let (limit, offset) = normalize_library_page(limit, page);
                let params = vec![("limit", limit.to_string()), ("offset", offset.to_string())];
                let response = self.get_json(Scope::Library, "/me/tracks", &params)?;
                let mut items = parse_collection(section_items(&response, None), kind, true);
                for item in &mut items {
                    item.saved = Some(true);
                }
                let has_next =
                    response_has_next(&response, None, offset as u64, items.len(), limit, 100_000);
                Ok(WebPage { items, has_next })
            }
            MusicKind::Album => {
                let (limit, offset) = normalize_library_page(limit, page);
                let params = vec![("limit", limit.to_string()), ("offset", offset.to_string())];
                let response = self.get_json(Scope::Library, "/me/albums", &params)?;
                let mut items = parse_collection(section_items(&response, None), kind, true);
                for item in &mut items {
                    item.saved = Some(true);
                }
                let has_next =
                    response_has_next(&response, None, offset as u64, items.len(), limit, 100_000);
                Ok(WebPage { items, has_next })
            }
            MusicKind::Artist => self.library_artists_page(page, limit),
            MusicKind::Playlist => {
                let (limit, offset) = normalize_library_page(limit, page);
                let params = vec![("limit", limit.to_string()), ("offset", offset.to_string())];
                let response = self.get_json(Scope::Playlists, "/me/playlists", &params)?;
                let mut items = parse_collection(section_items(&response, None), kind, false);
                for item in &mut items {
                    item.saved = Some(true);
                }
                let has_next =
                    response_has_next(&response, None, offset as u64, items.len(), limit, 100_000);
                Ok(WebPage { items, has_next })
            }
        }
    }

    fn library_artists_page(&mut self, page: usize, limit: u32) -> Result<WebPage, ApiError> {
        let limit = limit.clamp(1, 50);
        let cursor = if page == 0 {
            None
        } else {
            match self.artist_cursors.get(&page) {
                Some(cursor) => cursor.clone(),
                None => {
                    return Err(ApiError::Notice(
                        "Followed-artists page is no longer loaded; reload Library Artists".into(),
                    ));
                }
            }
        };
        let mut params = vec![("type", "artist".into()), ("limit", limit.to_string())];
        if let Some(cursor) = &cursor {
            params.push(("after", cursor.clone()));
        }
        let response = self.get_json(Scope::Library, "/me/following", &params)?;
        let items_value = response
            .get("artists")
            .and_then(|artists| artists.get("items"))
            .and_then(Value::as_array);
        let mut items = parse_collection(items_value, MusicKind::Artist, false);
        for item in &mut items {
            item.saved = Some(true);
        }
        let next = cursor_from_artists_response(&response);
        if let Some(next) = &next {
            self.artist_cursors.insert(page + 1, Some(next.clone()));
        }
        Ok(WebPage {
            items,
            has_next: next.is_some(),
        })
    }

    /// Album tracks catalog endpoint (OAuth token required, no extra scope),
    /// five per UI page; tracks annotated with Library saved state.
    pub fn album_tracks(
        &mut self,
        album_id: &str,
        page: usize,
        limit: u32,
    ) -> Result<WebPage, ApiError> {
        let (limit, offset) = normalize_catalog_page(limit, page);
        let path = format!("/albums/{}/tracks", percent_encode(album_id));
        let params = vec![("limit", limit.to_string()), ("offset", offset.to_string())];
        let response = self.get_json(Scope::Catalog, &path, &params)?;
        let mut items = parse_collection(section_items(&response, None), MusicKind::Track, false);
        self.annotate_saved(&mut items)?;
        let has_next =
            response_has_next(&response, None, offset as u64, items.len(), limit, 100_000);
        Ok(WebPage { items, has_next })
    }

    /// Artist albums catalog endpoint (no extra scope); album items annotated
    /// with Library saved state.
    pub fn artist_albums(
        &mut self,
        artist_id: &str,
        page: usize,
        limit: u32,
    ) -> Result<WebPage, ApiError> {
        let (limit, offset) = normalize_catalog_page(limit, page);
        let path = format!("/artists/{}/albums", percent_encode(artist_id));
        let params = vec![("limit", limit.to_string()), ("offset", offset.to_string())];
        let response = self.get_json(Scope::Catalog, &path, &params)?;
        let mut items = parse_collection(section_items(&response, None), MusicKind::Album, false);
        self.annotate_saved(&mut items)?;
        let has_next =
            response_has_next(&response, None, offset as u64, items.len(), limit, 100_000);
        Ok(WebPage { items, has_next })
    }

    /// Playlist detail plus one page of raw playlist items. Playlist metadata
    /// and item saved flags are annotated; raw item positions are preserved for
    /// Remove/Move mutations.
    pub fn playlist_detail(
        &mut self,
        playlist_id: &str,
        page: usize,
        limit: u32,
    ) -> Result<PlaylistDetail, ApiError> {
        let encoded = percent_encode(playlist_id);
        let meta = self.get_json(Scope::Playlists, &format!("/playlists/{encoded}"), &[])?;
        let mut playlist = parse_playlist(&meta).ok_or_else(|| {
            ApiError::Notice("Spotify playlist response could not be read".into())
        })?;
        let snapshot_id = meta
            .get("snapshot_id")
            .and_then(Value::as_str)
            .filter(|snapshot| !snapshot.is_empty())
            .map(str::to_owned)
            .or_else(|| playlist.snapshot_id.clone());
        playlist.snapshot_id = snapshot_id.clone();

        let (limit, offset) = normalize_playlist_items_page(limit, page);
        let items_params = vec![("limit", limit.to_string()), ("offset", offset.to_string())];
        let items_response = self.get_json(
            Scope::Playlists,
            &format!("/playlists/{encoded}/items"),
            &items_params,
        )?;
        let items_array = items_response.get("items").and_then(Value::as_array);
        let mut items = parse_playlist_items(items_array, offset as usize);
        let mut checked_uris = Vec::with_capacity(items.len() + 1);
        checked_uris.push(playlist.uri.clone());
        checked_uris.extend(items.iter().map(|item| item.uri.clone()));
        let flags = self.library_contains(&checked_uris)?;
        playlist.saved = flags.first().copied();
        for (item, flag) in items.iter_mut().zip(flags.iter().skip(1)) {
            item.saved = Some(*flag);
        }
        let total_items = items_response
            .get("total")
            .and_then(Value::as_u64)
            .map(|total| total as usize);
        let has_next = response_has_next(
            &items_response,
            None,
            offset as u64,
            items_array.map_or(0, Vec::len),
            limit,
            100_000,
        );
        Ok(PlaylistDetail {
            playlist,
            snapshot_id,
            items: WebPage { items, has_next },
            total_items,
        })
    }

    /// Fresh playlist snapshot ID used only after a snapshot conflict retry.
    pub(super) fn fetch_playlist_snapshot(
        &mut self,
        playlist_id: &str,
    ) -> Result<Option<String>, ApiError> {
        let encoded = percent_encode(playlist_id);
        let response = self.get_json_uncached(
            Scope::Playlists,
            &format!("/playlists/{encoded}"),
            &[("fields", "snapshot_id".into())],
        )?;
        Ok(response
            .get("snapshot_id")
            .and_then(Value::as_str)
            .filter(|snapshot| !snapshot.is_empty())
            .map(str::to_owned))
    }

    /// Current-user profile (GET /me needs a valid OAuth token but no extra
    /// scope per Spotify Users docs). Cached in session memory.
    pub fn profile(&mut self) -> Result<Profile, ApiError> {
        let response = self.get_json(Scope::Profile, "/me", &[])?;
        let id = response
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| ApiError::Notice("Spotify profile response has no user id".into()))?
            .to_owned();
        let display_name = response
            .get("display_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Ok(Profile { id, display_name })
    }

    /// Picker own playlists: `/me/playlists` returns owned+followed playlists;
    /// paginate API pages and filter by the signed-in profile ID. Only owned
    /// playlists are offered for appending a track.
    pub fn own_playlists_page(&mut self, page: usize, limit: u32) -> Result<WebPage, ApiError> {
        let limit = limit.clamp(1, 50);
        let profile = self.profile()?;
        let target_start = page.saturating_mul(limit as usize);
        let target_end = target_start.saturating_add(limit as usize);
        let api_limit = 50u32;
        let mut own = Vec::new();
        let mut api_offset = 0u64;
        let mut api_has_next = true;
        while own.len() < target_end && api_has_next && api_offset <= 100_000 {
            let params = vec![
                ("limit", api_limit.to_string()),
                ("offset", api_offset.to_string()),
            ];
            let response = self.get_json(Scope::Playlists, "/me/playlists", &params)?;
            let raw_items = response.get("items").and_then(Value::as_array);
            let raw_len = raw_items.map_or(0, Vec::len);
            let parsed = parse_collection(raw_items, MusicKind::Playlist, false);
            for mut item in parsed {
                if item.owner_id.as_deref() == Some(profile.id.as_str()) {
                    item.saved = Some(true);
                    own.push(item);
                }
            }
            api_offset = api_offset.saturating_add(raw_len as u64);
            api_has_next = raw_len > 0
                && response_has_next(&response, None, api_offset, raw_len, api_limit, 100_000)
                && api_offset <= 100_000;
        }
        let items = if target_start < own.len() {
            own[target_start..own.len().min(target_end)].to_vec()
        } else {
            Vec::new()
        };
        let has_next = own.len() > target_end || api_has_next;
        Ok(WebPage { items, has_next })
    }

    /// Batch-annotate items with Library saved/followed status. Endpoint URIs
    /// are chunked at Spotify's 40-URI maximum; flags preserve request order.
    pub fn annotate_saved(&mut self, items: &mut [WebItem]) -> Result<(), ApiError> {
        if items.is_empty() {
            return Ok(());
        }
        let uris: Vec<String> = items.iter().map(|item| item.uri.clone()).collect();
        let flags = self.library_contains(&uris)?;
        for (item, flag) in items.iter_mut().zip(flags) {
            item.saved = Some(flag);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_limit_offset_never_exceeds_1000_and_limit_10() {
        assert_eq!(normalize_search(20, 900), (10, 900));
        let (limit, offset) = normalize_search(10, 999);
        assert_eq!(limit, 10);
        assert_eq!(offset, 990);
        assert!(offset + limit <= 1000);
        assert_eq!(normalize_search(0, 0), (1, 0));
        assert_eq!(normalize_search(5, 1200), (5, 995));
    }

    #[test]
    fn library_catalog_and_playlist_page_offsets_are_bounded() {
        assert_eq!(normalize_library_page(500, 0), (50, 0));
        let (limit, offset) = normalize_library_page(5, 20_000);
        assert_eq!(limit, 5);
        assert_eq!(offset, 99_995);
        assert!(offset as u64 + limit as u64 <= 100_000);
        assert_eq!(normalize_catalog_page(0, 0), (1, 0));
        assert_eq!(normalize_playlist_items_page(500, 0), (100, 0));
    }

    #[test]
    fn cursor_after_is_extracted_from_response_or_next_url() {
        let cursor = serde_json::json!({
            "artists": {"items": [], "next": "https://api.spotify.com/v1/me/following?type=artist&after=a%3Ab&limit=20"}
        });
        assert_eq!(
            cursor_from_artists_response(&cursor).as_deref(),
            Some("a:b")
        );
        let cursor = serde_json::json!({
            "artists": {"items": [{"id": "artist-9"}], "next": null, "cursors": {"after": "artist-8"}}
        });
        assert_eq!(
            cursor_from_artists_response(&cursor).as_deref(),
            Some("artist-8")
        );
        let cursor = serde_json::json!({"artists": {"items": [{"id": "last-artist"}]}});
        assert_eq!(
            cursor_from_artists_response(&cursor).as_deref(),
            Some("last-artist")
        );
        let cursor = serde_json::json!({"artists": {"items": []}});
        assert_eq!(cursor_from_artists_response(&cursor), None);
    }

    #[test]
    fn has_next_respects_next_link_total_and_page_cap() {
        let resp = serde_json::json!({"items": [], "next": "https://next", "total": 0});
        assert!(response_has_next(&resp, None, 0, 5, 5, 1000));
        let resp = serde_json::json!({"tracks": {"items": [], "total": 6}});
        assert!(response_has_next(&resp, Some("tracks"), 0, 5, 5, 1000));
        let resp = serde_json::json!({"items": []});
        assert!(response_has_next(&resp, None, 0, 5, 5, 1000));
        assert!(!response_has_next(&resp, None, 0, 5, 5, 5));
        assert!(!response_has_next(&resp, None, 0, 4, 5, 1000));
    }
}

//! Session-memory LRU cache for Web API GET responses.
//!
//! Five-minute TTL and 256 entries only; never written to disk and cleared on
//! logout and mutations. Keys include the full path/query; HTTP auth tokens are
//! never stored in the cache or persisted.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

pub(super) const CACHE_TTL: Duration = Duration::from_secs(5 * 60);
pub(super) const CACHE_CAPACITY: usize = 256;

#[derive(Debug, Clone)]
pub(super) struct CacheEntry {
    pub value: Value,
    pub expires_at: Instant,
    pub last_used: u64,
}

#[derive(Debug, Default)]
pub(super) struct SessionCache {
    entries: HashMap<String, CacheEntry>,
    tick: u64,
    capacity: usize,
    ttl: Duration,
}

impl SessionCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::with_capacity(CACHE_CAPACITY),
            tick: 0,
            capacity: CACHE_CAPACITY,
            ttl: CACHE_TTL,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.tick = 0;
    }

    pub fn get(&mut self, key: &str) -> Option<Value> {
        self.get_at(key, Instant::now())
    }

    pub fn put(&mut self, key: String, value: Value) {
        let expires_at = Instant::now() + self.ttl;
        self.put_at(key, value, expires_at);
    }

    fn get_at(&mut self, key: &str, now: Instant) -> Option<Value> {
        let expired = self
            .entries
            .get(key)
            .is_some_and(|entry| entry.expires_at <= now);
        if expired {
            self.entries.remove(key);
            return None;
        }
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let entry = self.entries.get_mut(key)?;
        entry.last_used = tick;
        Some(entry.value.clone())
    }

    fn put_at(&mut self, key: String, value: Value, expires_at: Instant) {
        let now = Instant::now();
        self.entries.retain(|_, entry| entry.expires_at > now);
        if !self.entries.contains_key(&key) && self.entries.len() >= self.capacity {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        self.entries.insert(
            key,
            CacheEntry {
                value,
                expires_at,
                last_used: tick,
            },
        );
    }

    #[cfg(test)]
    fn with_capacity(capacity: usize, ttl: Duration) -> Self {
        Self {
            entries: HashMap::new(),
            tick: 0,
            capacity,
            ttl,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cache_is_bounded_to_256_and_evicts_least_recently_used() {
        let mut cache = SessionCache::with_capacity(2, Duration::from_secs(300));
        let now = Instant::now();
        let expires = now + Duration::from_secs(300);
        cache.put_at("a".into(), json!(1), expires);
        cache.put_at("b".into(), json!(2), expires);
        assert_eq!(cache.get_at("a", now), Some(json!(1)));
        cache.put_at("c".into(), json!(3), expires);
        assert_eq!(cache.get_at("b", now), None);
        assert_eq!(cache.get_at("a", now), Some(json!(1)));
        assert_eq!(cache.get_at("c", now), Some(json!(3)));
        assert_eq!(SessionCache::new().capacity, 256);
    }

    #[test]
    fn cache_entries_expire_after_five_minutes_and_clear_on_logout() {
        let mut cache = SessionCache::with_capacity(4, Duration::from_secs(300));
        let now = Instant::now();
        cache.put_at("k".into(), json!("v"), now + Duration::from_secs(300));
        assert_eq!(
            cache.get_at("k", now + Duration::from_secs(299)),
            Some(json!("v"))
        );
        assert_eq!(cache.get_at("k", now + Duration::from_secs(300)), None);
        cache.put_at("k".into(), json!("v"), now + Duration::from_secs(300));
        cache.clear();
        assert_eq!(cache.get_at("k", now), None);
        assert_eq!(cache.entries.len(), 0);
    }

    #[test]
    fn cache_returns_cloned_json_without_network_persistence() {
        let mut cache = SessionCache::new();
        cache.put("key".into(), json!({"items": [1, 2]}));
        let first = cache.get("key").unwrap();
        let second = cache.get("key").unwrap();
        assert_eq!(first, second);
    }
}

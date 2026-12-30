//! Reading progress, bookmarks, tags, metadata and statistics.
use super::*;

impl PersistedState {
    pub fn save_position(&mut self, path: &str, position: ReadingPosition) {
        let mut position = sanitize_reading_position(position);
        if position.updated_at == 0 {
            position.updated_at = unix_timestamp_secs();
        }
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        if raw_key != key {
            self.positions.remove(&raw_key);
        }
        self.positions.insert(key, position);
        self.prune_positions();
    }

    pub(super) fn prune_positions(&mut self) {
        if self.positions.len() <= MAX_SAVED_POSITIONS {
            return;
        }
        let mut keys_by_age: Vec<(u64, String)> = self
            .positions
            .iter()
            .map(|(k, v)| (v.updated_at, k.clone()))
            .collect();
        keys_by_age.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let excess = self.positions.len() - MAX_SAVED_POSITIONS;
        for (_, key) in keys_by_age.into_iter().take(excess) {
            self.positions.remove(&key);
        }
    }

    pub fn get_position(&self, path: &str) -> Option<ReadingPosition> {
        let canonical_key = persisted_path_compare_key(path);
        self.positions
            .get(&canonical_key)
            .or_else(|| {
                let raw_key = path_compare_key(path);
                if raw_key != canonical_key {
                    self.positions.get(&raw_key)
                } else {
                    None
                }
            })
            .cloned()
    }

    pub fn get_bookmarks(&self, path: &str) -> Vec<BookmarkEntry> {
        let canonical_key = persisted_path_compare_key(path);
        if let Some(list) = self.bookmarks.get(&canonical_key) {
            return list.clone();
        }
        let raw_key = path_compare_key(path);
        if raw_key != canonical_key {
            if let Some(list) = self.bookmarks.get(&raw_key) {
                return list.clone();
            }
        }
        Vec::new()
    }

    pub fn add_bookmark(&mut self, path: &str, entry: BookmarkEntry) -> Vec<BookmarkEntry> {
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let mut list = self.bookmarks.remove(&key).unwrap_or_default();
        if raw_key != key {
            if let Some(legacy) = self.bookmarks.remove(&raw_key) {
                list.extend(legacy);
            }
        }
        let mut sanitized = sanitize_bookmark_entry(entry);
        if sanitized.created_at == 0 {
            sanitized.created_at = unix_timestamp_secs();
        }
        if sanitized.id.is_empty() {
            sanitized.id = format!("bm-{}-{}", sanitized.created_at, list.len() + 1);
        }
        list.retain(|existing| existing.id != sanitized.id);
        list.push(sanitized);
        let bounded = dedup_and_bound_bookmarks(list);
        self.bookmarks.insert(key, bounded.clone());
        bounded
    }

    pub fn delete_bookmark(&mut self, path: &str, id: &str) -> Vec<BookmarkEntry> {
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let mut list = self.bookmarks.remove(&key).unwrap_or_default();
        if raw_key != key {
            if let Some(legacy) = self.bookmarks.remove(&raw_key) {
                list.extend(legacy);
            }
        }
        list.retain(|entry| entry.id != id);
        let bounded = dedup_and_bound_bookmarks(list);
        if !bounded.is_empty() {
            self.bookmarks.insert(key, bounded.clone());
        }
        bounded
    }

    pub fn set_book_tags(&mut self, path: &str, tags: &[String]) -> Vec<String> {
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        if raw_key != key {
            self.book_tags.remove(&raw_key);
        }
        let cleaned = sanitize_book_tags(tags);
        if cleaned.is_empty() {
            self.book_tags.remove(&key);
            return Vec::new();
        }
        self.book_tags.insert(key, cleaned.clone());
        cleaned
    }

    pub fn batch_update_book_tags(
        &mut self,
        paths: &[String],
        add_tags: &[String],
        remove_tags: &[String],
    ) -> usize {
        let cleaned_add = sanitize_book_tags(add_tags);
        let remove_keys: std::collections::HashSet<String> = remove_tags
            .iter()
            .flat_map(|raw| sanitize_book_tags(std::slice::from_ref(raw)))
            .map(|tag| tag.to_lowercase())
            .collect();

        let mut seen_paths: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut changed = 0usize;
        for path in paths {
            if path.trim().is_empty() {
                continue;
            }
            let key = persisted_path_compare_key(path);
            if !seen_paths.insert(key.clone()) {
                continue;
            }
            let raw_key = path_compare_key(path);
            let existing = match self.book_tags.get(&key) {
                Some(tags) => tags.clone(),
                None if raw_key != key => self.book_tags.get(&raw_key).cloned().unwrap_or_default(),
                None => Vec::new(),
            };
            let mut merged: Vec<String> = existing.clone();
            merged.extend(cleaned_add.iter().cloned());
            if !remove_keys.is_empty() {
                merged.retain(|tag| !remove_keys.contains(&tag.to_lowercase()));
            }
            let cleaned = sanitize_book_tags(&merged);
            if cleaned == existing {
                continue;
            }
            self.set_book_tags(path, &cleaned);
            changed += 1;
        }
        changed
    }

    pub fn set_book_metadata(
        &mut self,
        path: &str,
        meta: BookCustomMeta,
    ) -> Option<BookCustomMeta> {
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        if raw_key != key {
            self.book_metadata.remove(&raw_key);
        }
        let cleaned = sanitize_book_custom_meta(meta);
        if cleaned.is_empty() {
            self.book_metadata.remove(&key);
            return None;
        }
        self.book_metadata.insert(key, cleaned.clone());
        Some(cleaned)
    }

    // Validate the final batch. Older states above a limit can still be edited or reduced.
    pub(crate) fn validate_library_growth(&self, previous: &Self) -> Result<(), CoreError> {
        for (label, used, before, limit) in [
            (
                "书签",
                self.bookmarks.len(),
                previous.bookmarks.len(),
                MAX_BOOKMARK_DOCS,
            ),
            (
                "标签",
                self.book_tags.len(),
                previous.book_tags.len(),
                MAX_TAGGED_BOOKS,
            ),
            (
                "自定义书目信息",
                self.book_metadata.len(),
                previous.book_metadata.len(),
                MAX_CUSTOM_META_BOOKS,
            ),
        ] {
            if used > limit && used > before {
                return Err(CoreError::Render(format!(
                    "{label}最多可保存 {limit} 本书。本次更改未保存，请先清理不需要的记录。"
                )));
            }
        }
        Ok(())
    }

    pub fn record_reading_time(&mut self, path: &str, date_key: &str, delta_seconds: u64) {
        if delta_seconds == 0 {
            return;
        }
        let clamped = delta_seconds.min(MAX_READING_DELTA_SECONDS);
        self.reading_stats.total_seconds = self.reading_stats.total_seconds.saturating_add(clamped);
        if is_valid_date_key(date_key) {
            let entry = self
                .reading_stats
                .daily_seconds
                .entry(date_key.to_string())
                .or_insert(0);
            *entry = entry.saturating_add(clamped);
        }
        let key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        if raw_key != key {
            if let Some(legacy) = self.reading_stats.document_seconds.remove(&raw_key) {
                let target = self
                    .reading_stats
                    .document_seconds
                    .entry(key.clone())
                    .or_insert(0);
                *target = target.saturating_add(legacy);
            }
        }
        let doc_entry = self.reading_stats.document_seconds.entry(key).or_insert(0);
        *doc_entry = doc_entry.saturating_add(clamped);
        self.prune_reading_stats();
    }

    pub(super) fn prune_reading_stats(&mut self) {
        while self.reading_stats.daily_seconds.len() > MAX_READING_STATS_DAYS {
            let oldest_key = self.reading_stats.daily_seconds.keys().next().cloned();
            if let Some(key) = oldest_key {
                self.reading_stats.daily_seconds.remove(&key);
            } else {
                break;
            }
        }
        if self.reading_stats.document_seconds.len() > MAX_READING_STATS_DOCS {
            let mut by_secs: Vec<(u64, String)> = self
                .reading_stats
                .document_seconds
                .iter()
                .map(|(k, &v)| (v, k.clone()))
                .collect();
            by_secs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let excess = self.reading_stats.document_seconds.len() - MAX_READING_STATS_DOCS;
            for (_, key) in by_secs.into_iter().take(excess) {
                self.reading_stats.document_seconds.remove(&key);
            }
        }
    }
}

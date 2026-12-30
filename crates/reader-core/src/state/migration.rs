//! Normalize older state and merge aliases before exposing the catalog.
use super::*;

impl PersistedState {
    pub fn migrate_and_deduplicate(&mut self) {
        self.preferences = std::mem::take(&mut self.preferences).sanitized();
        self.dictionary_path = sanitize_dictionary_path(self.dictionary_path.take());

        if let Some(target) = self.last_target.as_mut() {
            target.path = normalize_display_path(Path::new(&target.path));
        }
        if let Some(active) = self.last_active_file.as_mut() {
            *active = normalize_persisted_path(active);
        }

        for target in &mut self.opened_targets {
            // Keep the authorized name. Re-resolving a changed parent here could
            // silently point a previously offline entry at a different root.
            target.path = normalize_display_path(Path::new(&target.path));
        }
        if self.opened_targets.is_empty() {
            if let Some(last) = self.last_target.clone() {
                self.opened_targets.push(last);
            }
        }
        let mut deduped_targets: Vec<WorkspaceTarget> =
            Vec::with_capacity(self.opened_targets.len());
        let mut seen_targets = HashSet::new();
        for target in self.opened_targets.drain(..) {
            if seen_targets.insert((
                target.kind == WorkspaceKind::Folder,
                path_compare_key(&target.path),
            )) {
                deduped_targets.push(target);
            }
        }
        // Old catalogs may contain both a folder and an explicit child.
        // Scan each overlapping root at most once, retaining unseen children.
        let mut visible = HashSet::new();
        for folder in deduped_targets
            .iter()
            .filter(|t| t.kind == WorkspaceKind::Folder)
        {
            let root = Path::new(&folder.path);
            if deduped_targets.iter().any(|t| {
                t.kind == WorkspaceKind::SingleFile && path_is_within(Path::new(&t.path), root)
            }) {
                if let Some(snapshot) = scanned_folder(root) {
                    visible.extend(snapshot.visible_file_keys());
                }
            }
        }
        deduped_targets.retain(|t| {
            t.kind != WorkspaceKind::SingleFile || !visible.contains(&path_compare_key(&t.path))
        });
        self.opened_targets = deduped_targets;

        let mut merged_recent: Vec<RecentEntry> = Vec::with_capacity(self.recent_files.len());
        let mut recent_index: HashMap<String, usize> = HashMap::new();

        for mut entry in self.recent_files.drain(..) {
            entry.path = normalize_persisted_path(&entry.path);
            entry.workspace_root = entry
                .workspace_root
                .take()
                .map(|root| normalize_persisted_path(&root));

            let key = path_compare_key(&entry.path);
            if let Some(&idx) = recent_index.get(&key) {
                let existing = &mut merged_recent[idx];
                if entry.last_opened_at > existing.last_opened_at {
                    if entry.workspace_kind.is_none() {
                        entry.workspace_kind = existing.workspace_kind;
                    }
                    if entry.workspace_root.is_none() {
                        entry.workspace_root = existing.workspace_root.clone();
                    }
                    *existing = entry;
                } else {
                    if existing.workspace_kind.is_none() {
                        existing.workspace_kind = entry.workspace_kind;
                    }
                    if existing.workspace_root.is_none() {
                        existing.workspace_root = entry.workspace_root;
                    }
                }
            } else {
                recent_index.insert(key, merged_recent.len());
                merged_recent.push(entry);
            }
        }

        merged_recent.sort_by_key(|a| std::cmp::Reverse(a.last_opened_at));
        merged_recent.truncate(MAX_RECENT_FILES);
        self.recent_files = merged_recent;

        let mut merged_favorites: Vec<FavoriteEntry> =
            Vec::with_capacity(self.favorite_files.len());
        let mut fav_index: HashMap<String, usize> = HashMap::new();
        for mut entry in self.favorite_files.drain(..) {
            entry.path = normalize_persisted_path(&entry.path);
            entry.workspace_root = entry
                .workspace_root
                .take()
                .map(|root| normalize_persisted_path(&root));

            let key = path_compare_key(&entry.path);
            if let Some(&idx) = fav_index.get(&key) {
                let existing = &mut merged_favorites[idx];
                if entry.pinned_at > existing.pinned_at {
                    if entry.workspace_kind.is_none() {
                        entry.workspace_kind = existing.workspace_kind;
                    }
                    if entry.workspace_root.is_none() {
                        entry.workspace_root = existing.workspace_root.clone();
                    }
                    *existing = entry;
                } else {
                    if existing.workspace_kind.is_none() {
                        existing.workspace_kind = entry.workspace_kind;
                    }
                    if existing.workspace_root.is_none() {
                        existing.workspace_root = entry.workspace_root;
                    }
                }
            } else {
                fav_index.insert(key, merged_favorites.len());
                merged_favorites.push(entry);
            }
        }
        merged_favorites.sort_by_key(|a| std::cmp::Reverse(a.pinned_at));
        merged_favorites.truncate(MAX_FAVORITE_FILES);
        self.favorite_files = merged_favorites;

        // Identity keys must use the same spelling as positions and bookmarks.
        // Prefer the highest revision, then the canonical key, then a stable
        // lexical tie-breaker so aliases do not randomly win on each startup.
        let mut identities: Vec<_> = self
            .book_identities
            .drain()
            .map(|(raw, id)| (persisted_path_compare_key(&raw), raw, id))
            .collect();
        identities.sort_by(|(a, raw_a, x), (b, raw_b, y)| {
            y.revision
                .cmp(&x.revision)
                .then_with(|| (raw_a != a).cmp(&(raw_b != b)))
                .then_with(|| raw_a.cmp(raw_b))
        });
        for (key, _, identity) in identities {
            if !key.trim().is_empty() {
                self.book_identities.entry(key).or_insert(identity);
            }
        }

        let mut merged_positions: HashMap<String, ReadingPosition> =
            HashMap::with_capacity(self.positions.len());
        for (raw_key, raw_pos) in self.positions.drain() {
            let pos = sanitize_reading_position(raw_pos);
            let normalized_key = persisted_path_compare_key(&raw_key);
            match merged_positions.get_mut(&normalized_key) {
                Some(existing) if pos.updated_at > existing.updated_at => {
                    *existing = pos;
                }
                Some(_) => {}
                None => {
                    merged_positions.insert(normalized_key, pos);
                }
            }
        }
        self.window_preferences = self.window_preferences.clone().sanitized();
        self.saved_window_bounds = self
            .saved_window_bounds
            .clone()
            .map(SavedWindowBounds::sanitized);
        self.positions = merged_positions;
        self.prune_positions();

        let mut merged_bookmarks: HashMap<String, Vec<BookmarkEntry>> =
            HashMap::with_capacity(self.bookmarks.len());
        for (raw_key, entries) in self.bookmarks.drain() {
            let normalized_key = persisted_path_compare_key(&raw_key);
            let slot = merged_bookmarks.entry(normalized_key).or_default();
            slot.extend(entries);
        }
        self.bookmarks = merged_bookmarks
            .into_iter()
            .filter_map(|(k, entries)| {
                let cleaned = dedup_and_bound_bookmarks(entries);
                (!cleaned.is_empty()).then_some((k, cleaned))
            })
            .collect();

        let mut merged_tags: HashMap<String, Vec<String>> =
            HashMap::with_capacity(self.book_tags.len());
        for (raw_key, tags) in self.book_tags.drain() {
            let normalized_key = persisted_path_compare_key(&raw_key);
            let slot = merged_tags.entry(normalized_key).or_default();
            slot.extend(tags);
        }
        self.book_tags = merged_tags
            .into_iter()
            .filter_map(|(k, tags)| {
                let cleaned = sanitize_book_tags(&tags);
                (!cleaned.is_empty()).then_some((k, cleaned))
            })
            .collect();

        let mut merged_meta: HashMap<String, BookCustomMeta> =
            HashMap::with_capacity(self.book_metadata.len());
        for (raw_key, meta) in self.book_metadata.drain() {
            let normalized_key = persisted_path_compare_key(&raw_key);
            let cleaned = sanitize_book_custom_meta(meta);
            if cleaned.is_empty() {
                continue;
            }
            match merged_meta.get_mut(&normalized_key) {
                Some(existing) => merge_book_custom_meta(existing, cleaned),
                None => {
                    merged_meta.insert(normalized_key, cleaned);
                }
            }
        }
        self.book_metadata = merged_meta;

        let mut merged_daily: BTreeMap<String, u64> = BTreeMap::new();
        for (day, secs) in std::mem::take(&mut self.reading_stats.daily_seconds) {
            if is_valid_date_key(&day) && secs > 0 {
                let entry = merged_daily.entry(day).or_insert(0);
                *entry = entry.saturating_add(secs);
            }
        }
        let mut merged_doc_secs: HashMap<String, u64> = HashMap::new();
        for (raw_key, secs) in std::mem::take(&mut self.reading_stats.document_seconds) {
            if secs > 0 {
                let normalized_key = persisted_path_compare_key(&raw_key);
                let entry = merged_doc_secs.entry(normalized_key).or_insert(0);
                *entry = entry.saturating_add(secs);
            }
        }
        self.reading_stats.daily_seconds = merged_daily;
        self.reading_stats.document_seconds = merged_doc_secs;
        self.prune_reading_stats();
    }
}

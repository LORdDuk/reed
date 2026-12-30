//! Shelf membership, history and favorites.
use super::*;

impl PersistedState {
    pub fn record_open_target(&mut self, target: WorkspaceTarget) {
        self.add_opened_target(target);
    }

    pub fn shelf_usage(&self) -> ShelfUsage {
        ShelfUsage::from_kinds(self.opened_targets.iter().map(|target| target.kind))
    }

    pub fn add_opened_target(&mut self, mut target: WorkspaceTarget) {
        target.path = normalize_persisted_path(&target.path);
        let target_key = path_compare_key(&target.path);

        match target.kind {
            WorkspaceKind::SingleFile => {
                let target_path = Path::new(&target.path);
                let covering_folder = self
                    .opened_targets
                    .iter()
                    .filter(|existing| existing.kind == WorkspaceKind::Folder)
                    .filter_map(|existing| {
                        let root_path = Path::new(&existing.path);
                        if path_is_within(target_path, root_path)
                            && !path_has_ignored_dir_relative_to(target_path, root_path)
                            && scanned_folder(root_path).is_some_and(|snapshot| {
                                crate::contains_file(&snapshot, &target.path)
                            })
                        {
                            Some((root_path.components().count(), existing.clone()))
                        } else {
                            None
                        }
                    })
                    .max_by_key(|(depth, _)| *depth)
                    .map(|(_, ws)| ws);
                if let Some(folder) = covering_folder {
                    self.last_target = Some(folder);
                    return;
                }
                self.last_target = Some(target.clone());
                if !self.opened_targets.iter().any(|existing| {
                    existing.kind == WorkspaceKind::SingleFile
                        && path_compare_key(&existing.path) == target_key
                }) {
                    self.opened_targets.push(target);
                }
            }
            WorkspaceKind::Folder => {
                self.last_target = Some(target.clone());
                let folder_path = Path::new(&target.path);
                if let Some(snapshot) = scanned_folder(folder_path) {
                    let visible = snapshot.visible_file_keys();
                    self.opened_targets.retain(|existing| {
                        existing.kind != WorkspaceKind::SingleFile
                            || !visible.contains(&path_compare_key(&existing.path))
                    });
                }
                if !self.opened_targets.iter().any(|existing| {
                    existing.kind == WorkspaceKind::Folder
                        && path_compare_key(&existing.path) == target_key
                }) {
                    self.opened_targets.push(target);
                }
            }
        }

        // Keep the complete candidate until the transaction is validated.
        // A folder later in the same batch can absorb single-file roots.
    }

    pub fn remove_opened_target(&mut self, root_path: &str) -> bool {
        let canonical_key = persisted_path_compare_key(root_path);
        let raw_key = path_compare_key(root_path);
        let matches = |candidate: &str| {
            let ck = persisted_path_compare_key(candidate);
            let rk = path_compare_key(candidate);
            ck == canonical_key || rk == raw_key || ck == raw_key || rk == canonical_key
        };

        let mut removed_folder_roots: Vec<PathBuf> = Vec::new();
        let before = self.opened_targets.len();
        self.opened_targets.retain(|t| {
            if matches(&t.path) {
                if t.kind == WorkspaceKind::Folder {
                    removed_folder_roots.push(PathBuf::from(normalize_persisted_path(&t.path)));
                }
                false
            } else {
                true
            }
        });
        let removed = self.opened_targets.len() != before;
        let last_invalid = self.opened_targets.is_empty()
            || self.last_target.as_ref().is_some_and(|t| {
                matches(&t.path)
                    || removed_folder_roots.iter().any(|fr| {
                        t.kind == WorkspaceKind::SingleFile
                            && path_is_within(Path::new(&normalize_persisted_path(&t.path)), fr)
                    })
            });
        if last_invalid {
            self.last_target = self.opened_targets.first().cloned();
        }
        removed
    }

    pub fn remove_recent_file(&mut self, path: &str) -> bool {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let before = self.recent_files.len();
        self.recent_files.retain(|entry| {
            let ek = path_compare_key(&entry.path);
            let eck = persisted_path_compare_key(&entry.path);
            ek != canonical_key && ek != raw_key && eck != canonical_key && eck != raw_key
        });
        self.recent_files.len() != before
    }

    pub fn clear_recent_files(&mut self) -> usize {
        let count = self.recent_files.len();
        self.recent_files.clear();
        count
    }

    pub fn clear_position(&mut self, path: &str) -> bool {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let removed_canonical = self.positions.remove(&canonical_key).is_some();
        let removed_raw = if raw_key != canonical_key {
            self.positions.remove(&raw_key).is_some()
        } else {
            false
        };
        removed_canonical || removed_raw
    }

    /// Removes an imported single-file bookshelf item.
    ///
    /// Only the matching `SingleFile` entry in `opened_targets` is removed (plus a
    /// `last_target` fallback). Browsing/reading records (`recent_files`,
    /// `favorite_files`, `positions`, `bookmarks`, `book_tags`) are intentionally
    /// preserved so removing a shelf import never erases reading history.
    pub fn remove_single_file_library_item(&mut self, path: &str) {
        self.remove_single_file_library_items([path]);
    }

    /// Traverse the catalog only once when removing a large selection.
    pub fn remove_single_file_library_items<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a str>,
    ) {
        let mut keys = HashSet::new();
        for path in paths {
            keys.insert(path_compare_key(path));
            keys.insert(persisted_path_compare_key(path));
        }
        if keys.is_empty() {
            return;
        }
        let matches = |candidate: &str| {
            keys.contains(&path_compare_key(candidate))
                || keys.contains(&persisted_path_compare_key(candidate))
        };

        self.opened_targets
            .retain(|t| !(t.kind == WorkspaceKind::SingleFile && matches(&t.path)));
        if self
            .last_target
            .as_ref()
            .is_some_and(|t| t.kind == WorkspaceKind::SingleFile && matches(&t.path))
        {
            self.last_target = self.opened_targets.first().cloned();
        }
    }

    /// Clears imported bookshelf roots only (`opened_targets` / `last_target`).
    ///
    /// Browsing history (`recent_files`) is cleared separately by
    /// [`Self::clear_recent_files`]; `favorite_files` are also preserved here.
    pub fn clear_library_records(&mut self) {
        self.opened_targets.clear();
        self.last_target = None;
    }

    fn has_reading_records(&self, key: &str) -> bool {
        self.positions.contains_key(key)
            || self.bookmarks.contains_key(key)
            || self.book_tags.contains_key(key)
            || self.book_metadata.contains_key(key)
            || self.reading_stats.document_seconds.contains_key(key)
            || self
                .favorite_files
                .iter()
                .any(|f| path_compare_key(&f.path) == key)
            || self
                .recent_files
                .iter()
                .any(|r| path_compare_key(&r.path) == key)
            || self
                .last_active_file
                .as_deref()
                .is_some_and(|p| path_compare_key(p) == key)
    }

    /// An identity can outlive its shelf entry. Only forget a local identity
    /// if the caller can also rule out annotation sidecars for that document.
    pub fn prune_unused_book_identities(&mut self, no_sidecars: impl Fn(&str) -> bool) {
        let mut identities = std::mem::take(&mut self.book_identities);
        identities.retain(|key, id| {
            id.source_id.is_some()
                || id.source_book_id.is_some()
                || !id.chapters.is_empty()
                || id.revision != 0
                || self.has_reading_records(key)
                || !no_sidecars(key)
        });
        self.book_identities = identities;
    }

    pub fn remove_file_history(&mut self, path: &str) {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let matches = |candidate: &str| {
            let ck = persisted_path_compare_key(candidate);
            let rk = path_compare_key(candidate);
            ck == canonical_key || rk == raw_key || ck == raw_key || rk == canonical_key
        };
        let matches_lexical = |candidate: &str| {
            let rk = path_compare_key(candidate);
            rk == canonical_key || rk == raw_key
        };

        self.recent_files.retain(|entry| !matches(&entry.path));
        self.favorite_files.retain(|entry| !matches(&entry.path));
        self.positions.retain(|k, _| !matches_lexical(k));
        self.bookmarks.retain(|k, _| !matches_lexical(k));
        self.book_tags.retain(|k, _| !matches_lexical(k));
        self.book_metadata.retain(|k, _| !matches_lexical(k));
        self.book_identities.retain(|k, _| !matches_lexical(k));
        self.reading_stats
            .document_seconds
            .retain(|k, _| !matches_lexical(k));
        self.opened_targets
            .retain(|t| !(t.kind == WorkspaceKind::SingleFile && matches(&t.path)));
        if self.last_active_file.as_deref().is_some_and(matches) {
            self.last_active_file = None;
        }
        if self
            .last_target
            .as_ref()
            .is_some_and(|t| t.kind == WorkspaceKind::SingleFile && matches(&t.path))
        {
            self.last_target = self.opened_targets.first().cloned();
        }
    }

    pub fn rename_file_history(
        &mut self,
        old_path: &str,
        new_path: &str,
        new_file_name: &str,
        new_title: Option<&str>,
    ) {
        self.rename_file_history_with_annotations(
            old_path,
            new_path,
            new_file_name,
            new_title,
            false,
        );
    }

    pub fn rename_file_history_with_annotations(
        &mut self,
        old_path: &str,
        new_path: &str,
        new_file_name: &str,
        new_title: Option<&str>,
        has_annotations: bool,
    ) {
        let normalized_new = normalize_persisted_path(new_path);
        let new_canonical_key = persisted_path_compare_key(&normalized_new);
        let old_canonical_key = persisted_path_compare_key(old_path);
        let old_raw_key = path_compare_key(old_path);
        let matches_old = |candidate: &str| {
            let ck = persisted_path_compare_key(candidate);
            let rk = path_compare_key(candidate);
            ck == old_canonical_key
                || rk == old_raw_key
                || ck == old_raw_key
                || rk == old_canonical_key
        };
        let matches_old_lexical = |candidate: &str| {
            let rk = path_compare_key(candidate);
            rk == old_canonical_key || rk == old_raw_key
        };

        let mut updated_recent: Vec<RecentEntry> = Vec::with_capacity(self.recent_files.len());
        let mut seen_keys: HashMap<String, usize> = HashMap::new();
        let evict_dest_orphan =
            new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key;
        if evict_dest_orphan {
            let existing = self
                .book_identities
                .remove(&old_canonical_key)
                .or_else(|| self.book_identities.remove(&old_raw_key));
            self.book_identities.remove(&new_canonical_key);
            if existing.is_some()
                || has_annotations
                || self.has_reading_records(&old_canonical_key)
                || self.has_reading_records(&old_raw_key)
            {
                let mut identity = existing.unwrap_or_else(|| {
                    crate::backup::BookIdentity::unused_local(self, &old_canonical_key)
                });
                identity.remember(old_path);
                self.book_identities
                    .insert(new_canonical_key.clone(), identity);
            }
        }
        for mut entry in self.recent_files.drain(..) {
            if matches_old(&entry.path) {
                entry.path = normalized_new.clone();
                entry.file_name = new_file_name.to_string();
                if let Some(title) = new_title {
                    entry.title = title.to_string();
                }
                if entry.workspace_kind == Some(WorkspaceKind::SingleFile) {
                    entry.workspace_root = Some(normalized_new.clone());
                }
            } else if evict_dest_orphan
                && persisted_path_compare_key(&entry.path) == new_canonical_key
            {
                // Evict stale orphaned recent entry already at the destination path.
                continue;
            }
            let key = persisted_path_compare_key(&entry.path);
            if let Some(&idx) = seen_keys.get(&key) {
                if entry.last_opened_at > updated_recent[idx].last_opened_at {
                    updated_recent[idx] = entry;
                }
            } else {
                seen_keys.insert(key, updated_recent.len());
                updated_recent.push(entry);
            }
        }
        updated_recent.sort_by_key(|a| std::cmp::Reverse(a.last_opened_at));
        updated_recent.truncate(MAX_RECENT_FILES);
        self.recent_files = updated_recent;

        let mut updated_favorites: Vec<FavoriteEntry> =
            Vec::with_capacity(self.favorite_files.len());
        let mut seen_fav_keys: HashMap<String, usize> = HashMap::new();
        for mut entry in self.favorite_files.drain(..) {
            if matches_old(&entry.path) {
                entry.path = normalized_new.clone();
                entry.file_name = new_file_name.to_string();
                if let Some(title) = new_title {
                    entry.title = title.to_string();
                }
                if entry.workspace_kind == Some(WorkspaceKind::SingleFile) {
                    entry.workspace_root = Some(normalized_new.clone());
                }
            } else if evict_dest_orphan
                && persisted_path_compare_key(&entry.path) == new_canonical_key
            {
                // Evict stale orphaned favorite already at the destination path.
                continue;
            }
            let key = persisted_path_compare_key(&entry.path);
            if let Some(&idx) = seen_fav_keys.get(&key) {
                if entry.pinned_at > updated_favorites[idx].pinned_at {
                    updated_favorites[idx] = entry;
                }
            } else {
                seen_fav_keys.insert(key, updated_favorites.len());
                updated_favorites.push(entry);
            }
        }
        updated_favorites.sort_by_key(|a| std::cmp::Reverse(a.pinned_at));
        updated_favorites.truncate(MAX_FAVORITE_FILES);
        self.favorite_files = updated_favorites;

        let matching_pos_keys: Vec<String> = self
            .positions
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut best_pos: Option<ReadingPosition> = None;
        for key in matching_pos_keys {
            if let Some(pos) = self.positions.remove(&key) {
                match &best_pos {
                    Some(existing) if existing.updated_at >= pos.updated_at => {}
                    _ => best_pos = Some(pos),
                }
            }
        }
        // Always clear any orphaned position at the destination key before inserting `best_pos`.
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.positions.remove(&new_canonical_key);
        }
        if let Some(pos) = best_pos {
            self.positions.insert(new_canonical_key.clone(), pos);
        }

        // Migrate bookmarks, evicting any stale orphan at destination.
        let matching_bm_keys: Vec<String> = self
            .bookmarks
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut moved_bookmarks: Vec<BookmarkEntry> = Vec::new();
        for key in matching_bm_keys {
            if let Some(list) = self.bookmarks.remove(&key) {
                moved_bookmarks.extend(list);
            }
        }
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.bookmarks.remove(&new_canonical_key);
        }
        if !moved_bookmarks.is_empty() {
            let deduped = dedup_and_bound_bookmarks(moved_bookmarks);
            if !deduped.is_empty() {
                self.bookmarks.insert(new_canonical_key.clone(), deduped);
            }
        }

        // Migrate book tags, evicting any stale orphan at destination.
        let matching_tag_keys: Vec<String> = self
            .book_tags
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut moved_tags: Vec<String> = Vec::new();
        for key in matching_tag_keys {
            if let Some(tags) = self.book_tags.remove(&key) {
                moved_tags.extend(tags);
            }
        }
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.book_tags.remove(&new_canonical_key);
        }
        let cleaned_tags = sanitize_book_tags(&moved_tags);
        if !cleaned_tags.is_empty() {
            self.book_tags
                .insert(new_canonical_key.clone(), cleaned_tags);
        }

        // Migrate custom book metadata, evicting any stale orphan at destination.
        let matching_meta_keys: Vec<String> = self
            .book_metadata
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut moved_meta: Option<BookCustomMeta> = None;
        for key in matching_meta_keys {
            if let Some(meta) = self.book_metadata.remove(&key) {
                match moved_meta.as_mut() {
                    Some(existing) => merge_book_custom_meta(existing, meta),
                    None => moved_meta = Some(meta),
                }
            }
        }
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.book_metadata.remove(&new_canonical_key);
        }
        if let Some(meta) = moved_meta {
            let cleaned_meta = sanitize_book_custom_meta(meta);
            if !cleaned_meta.is_empty() {
                self.book_metadata
                    .insert(new_canonical_key.clone(), cleaned_meta);
            }
        }

        // Migrate per-document reading time, evicting any stale orphan at destination.
        let matching_stat_keys: Vec<String> = self
            .reading_stats
            .document_seconds
            .keys()
            .filter(|k| matches_old_lexical(k))
            .cloned()
            .collect();
        let mut moved_seconds = 0u64;
        for key in matching_stat_keys {
            if let Some(secs) = self.reading_stats.document_seconds.remove(&key) {
                moved_seconds = moved_seconds.saturating_add(secs);
            }
        }
        if new_canonical_key != old_canonical_key && new_canonical_key != old_raw_key {
            self.reading_stats
                .document_seconds
                .remove(&new_canonical_key);
        }
        if moved_seconds > 0 {
            self.reading_stats
                .document_seconds
                .insert(new_canonical_key.clone(), moved_seconds);
        }

        if self.last_active_file.as_deref().is_some_and(matches_old) {
            self.last_active_file = Some(normalized_new.clone());
        }

        for target in &mut self.opened_targets {
            if target.kind == WorkspaceKind::SingleFile && matches_old(&target.path) {
                target.path = normalized_new.clone();
            }
        }
        let mut deduped: Vec<WorkspaceTarget> = Vec::with_capacity(self.opened_targets.len());
        for target in self.opened_targets.drain(..) {
            let key = path_compare_key(&target.path);
            if !deduped.iter().any(|existing| {
                existing.kind == target.kind && path_compare_key(&existing.path) == key
            }) {
                deduped.push(target);
            }
        }
        self.opened_targets = deduped;

        if let Some(last) = self.last_target.as_mut() {
            if last.kind == WorkspaceKind::SingleFile && matches_old(&last.path) {
                last.path = normalized_new;
            }
        }
    }

    pub fn record_open_file(
        &mut self,
        path: String,
        title: String,
        file_name: String,
        workspace_target: Option<&WorkspaceTarget>,
    ) {
        let now = unix_timestamp_secs();
        let normalized_path = normalize_persisted_path(&path);
        let target_key = path_compare_key(&normalized_path);
        let raw_key = path_compare_key(&path);
        let normalized_root = workspace_target.map(|t| normalize_persisted_path(&t.path));

        self.last_active_file = Some(normalized_path.clone());
        self.recent_files.retain(|entry| {
            let entry_key = path_compare_key(&entry.path);
            entry_key != target_key
                && entry_key != raw_key
                && persisted_path_compare_key(&entry.path) != target_key
        });

        self.recent_files.insert(
            0,
            RecentEntry {
                path: normalized_path.clone(),
                title: title.clone(),
                file_name,
                last_opened_at: now,
                workspace_kind: workspace_target.map(|t| t.kind),
                workspace_root: normalized_root.clone(),
            },
        );
        self.recent_files.truncate(MAX_RECENT_FILES);

        for fav in &mut self.favorite_files {
            let fav_key = path_compare_key(&fav.path);
            if fav_key == target_key
                || fav_key == raw_key
                || persisted_path_compare_key(&fav.path) == target_key
            {
                if !title.trim().is_empty() {
                    fav.title = title.clone();
                }
                if fav.workspace_kind.is_none() {
                    fav.workspace_kind = workspace_target.map(|t| t.kind);
                }
                if fav.workspace_root.is_none() {
                    fav.workspace_root = normalized_root.clone();
                }
            }
        }
    }

    pub fn is_favorite(&self, path: &str) -> bool {
        self.find_favorite(path).is_some()
    }

    pub fn find_favorite(&self, path: &str) -> Option<FavoriteEntry> {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        self.favorite_files
            .iter()
            .find(|entry| {
                let entry_key = path_compare_key(&entry.path);
                entry_key == canonical_key
                    || entry_key == raw_key
                    || persisted_path_compare_key(&entry.path) == canonical_key
            })
            .cloned()
    }

    pub fn remove_favorite(&mut self, path: &str) -> bool {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        let before = self.favorite_files.len();
        self.favorite_files.retain(|entry| {
            let ek = path_compare_key(&entry.path);
            let eck = persisted_path_compare_key(&entry.path);
            ek != canonical_key && ek != raw_key && eck != canonical_key && eck != raw_key
        });
        self.favorite_files.len() != before
    }

    pub fn toggle_favorite(
        &mut self,
        path: String,
        title: String,
        file_name: String,
        workspace_target: Option<&WorkspaceTarget>,
    ) -> bool {
        if self.remove_favorite(&path) {
            return false;
        }
        let now = unix_timestamp_secs();
        let normalized_path = normalize_persisted_path(&path);
        let normalized_root = workspace_target.map(|t| normalize_persisted_path(&t.path));
        self.favorite_files.insert(
            0,
            FavoriteEntry {
                path: normalized_path,
                title,
                file_name,
                pinned_at: now,
                workspace_kind: workspace_target.map(|t| t.kind),
                workspace_root: normalized_root,
            },
        );
        self.favorite_files.truncate(MAX_FAVORITE_FILES);
        true
    }

    pub fn find_recent(&self, path: &str) -> Option<RecentEntry> {
        let canonical_key = persisted_path_compare_key(path);
        let raw_key = path_compare_key(path);
        self.recent_files
            .iter()
            .find(|entry| {
                let entry_key = path_compare_key(&entry.path);
                entry_key == canonical_key
                    || entry_key == raw_key
                    || persisted_path_compare_key(&entry.path) == canonical_key
            })
            .cloned()
    }
}

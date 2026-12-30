//! Initial session snapshot, launch priority and restoration of persisted workspaces.
use super::*;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPayload {
    pub session_epoch: u64,
    pub theme: ThemeMode,
    pub preferences: ReaderPreferences,
    pub window_mode: crate::window_mode::WindowModeSnapshot,
    pub close_behavior: CloseBehavior,
    pub raw_html_policy: RawHtmlPolicy,
    pub annotation_storage: AnnotationStorageMode,
    pub auto_check_updates: bool,
    pub remember_window_bounds: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_info: Option<DictionaryInfo>,
    pub app_version: String,
    pub install_kind: crate::updater::InstallKind,
    pub platform: String,
    pub is_mobile: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mobile_library_root: Option<String>,
    pub tray_available: bool,
    pub recent_files: Vec<RecentEntry>,
    pub favorite_files: Vec<FavoriteEntry>,
    #[serde(default)]
    pub reading_progress: HashMap<String, f64>,
    #[serde(default)]
    pub book_tags: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub book_metadata: HashMap<String, BookCustomMeta>,
    #[serde(default)]
    pub reading_stats: ReadingStats,
    #[serde(default)]
    pub active_bookmarks: Vec<BookmarkEntry>,
    pub workspace: Option<WorkspaceSnapshot>,
    pub workspaces: Vec<WorkspaceSnapshot>,
    #[serde(default)]
    pub unavailable_targets: Vec<WorkspaceTarget>,
    pub active_document: Option<RenderedDocument>,
    // Cold CLI launches have no event token. A failed event may have one even
    // when the active document is just a restored book or the sample guide.
    pub opened_file_explicitly: bool,
    pub active_position: Option<ReadingPosition>,
    pub samples_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_launch_token: Option<u64>,
}

pub(super) fn collect_reading_progress_map(state: &AppState) -> HashMap<String, f64> {
    let Ok(session) = state.session.lock() else {
        return HashMap::new();
    };
    collect_reading_progress_from_state(session.store.state(), &session.workspaces)
}

fn collect_book_metadata_map(state: &AppState) -> HashMap<String, BookCustomMeta> {
    let Ok(session) = state.session.lock() else {
        return HashMap::new();
    };
    session.store.state().book_metadata.clone()
}

fn collect_bootstrap_v140_fields(
    state: &AppState,
    active_path: Option<&str>,
) -> (
    HashMap<String, Vec<String>>,
    ReadingStats,
    Vec<BookmarkEntry>,
) {
    let Ok(session) = state.session.lock() else {
        return (HashMap::new(), ReadingStats::default(), Vec::new());
    };
    let st = session.store.state();
    let active_bookmarks = active_path.map(|p| st.get_bookmarks(p)).unwrap_or_default();
    (
        st.book_tags.clone(),
        st.reading_stats.clone(),
        active_bookmarks,
    )
}

fn current_platform_name() -> &'static str {
    std::env::consts::OS
}

#[tauri::command]
pub async fn bootstrap_session(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BootstrapPayload, String> {
    let stamp = state.begin_new_session();
    state.mark_webview_ready();
    let samples_dir = resolve_samples_dir(&app);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let mut payload = bootstrap_session_with_stamp(samples_dir, stamp, &state, cfg!(mobile))?;
        #[cfg(mobile)]
        {
            payload.mobile_library_root = crate::mobile_io::mobile_library_dir(&app)
                .ok()
                .map(|path| normalize_display_path(&canonical_display_path(&path)));
        }
        if let Some(wm_state) = app.try_state::<crate::window_mode::WindowModeState>() {
            payload.window_mode = wm_state.snapshot();
        }
        let active_path = payload
            .active_document
            .as_ref()
            .and_then(|d| d.path.as_deref());
        sync_watcher_from_state(&app, &state, active_path);
        Ok(payload)
    })
    .await
}

#[cfg(test)]
pub(crate) fn bootstrap_session_with_samples(
    samples_dir: Option<PathBuf>,
    state: &AppState,
) -> Result<BootstrapPayload, String> {
    let stamp = state.begin_new_session();
    state.mark_webview_ready();
    bootstrap_session_with_stamp(samples_dir, stamp, state, cfg!(mobile))
}

pub(crate) fn resolve_sample_guide_target(samples_dir: &Path) -> PathBuf {
    let welcome = samples_dir.join("welcome.md");
    if welcome.is_file() {
        return welcome;
    }
    samples_dir.to_path_buf()
}

pub(super) fn bootstrap_session_with_stamp(
    samples_dir: Option<PathBuf>,
    stamp: RequestStamp,
    state: &AppState,
    is_mobile: bool,
) -> Result<BootstrapPayload, String> {
    let samples_available = samples_dir.is_some();
    let sample_guide_target = samples_dir.as_deref().map(resolve_sample_guide_target);
    let app_version = crate::updater::current_app_version();
    let install_kind = crate::updater::detect_install_kind();
    let platform = current_platform_name().to_string();

    let (
        theme,
        preferences,
        close_behavior,
        raw_html_policy,
        annotation_storage,
        auto_check_updates,
        remember_window_bounds,
        raw_opened_targets,
        last_target,
        last_active_file,
        raw_recent_files,
        favorite_files,
        mut bootstrap_error,
    ) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let s = session.store.state();
        (
            s.theme,
            s.preferences.clone(),
            s.close_behavior,
            s.raw_html_policy,
            s.annotation_storage,
            s.auto_check_updates,
            s.remember_window_bounds,
            s.opened_targets.clone(),
            s.last_target.clone(),
            s.last_active_file.clone(),
            s.recent_files.clone(),
            s.favorite_files.clone(),
            session.store.read_only_reason().map(str::to_owned),
        )
    };
    let mut unavailable_keys = HashSet::new();
    let mut removed_target_keys = HashSet::new();
    for (target, status) in raw_opened_targets
        .iter()
        .zip(map_shelf(&raw_opened_targets, shelf_target_status))
    {
        let key = path_compare_key_local(&target.path);
        match status {
            ShelfTargetStatus::Ready => {}
            ShelfTargetStatus::Unavailable => {
                unavailable_keys.insert(key);
            }
            ShelfTargetStatus::Invalid => {
                removed_target_keys.insert(key);
            }
        }
    }
    let removed_recent_keys: HashSet<String> = raw_recent_files
        .iter()
        .filter(|r| !is_valid_recent_local_file(&r.path))
        .map(|r| path_compare_key_local(&r.path))
        .collect();
    let removed_favorite_keys: HashSet<String> = favorite_files
        .iter()
        .filter(|f| !is_valid_recent_local_file(&f.path))
        .map(|f| path_compare_key_local(&f.path))
        .collect();
    let prune_last_target = last_target
        .as_ref()
        .map(|t| shelf_target_status(t) != ShelfTargetStatus::Ready)
        .unwrap_or(false);
    let prune_last_active = last_active_file
        .as_deref()
        .map(|f| !is_valid_recent_local_file(f))
        .unwrap_or(false);
    let legacy_samples_migration: Option<(PathBuf, PathBuf)> =
        match (samples_dir.as_ref(), sample_guide_target.as_ref()) {
            (Some(sdir), Some(guide)) if guide != sdir => {
                Some((canonical_display_path(sdir), canonical_display_path(guide)))
            }
            _ => None,
        };
    let matches_legacy_samples = |t: &WorkspaceTarget, sdir: &Path| -> bool {
        if t.kind != WorkspaceKind::Folder {
            return false;
        }
        let p = Path::new(&t.path);
        paths_equal(p, sdir) || (!is_unc_path(p) && paths_equal(&canonical_display_path(p), sdir))
    };
    let migrate_legacy_samples_folder = legacy_samples_migration
        .as_ref()
        .map(|(sdir, _)| {
            raw_opened_targets
                .iter()
                .any(|t| matches_legacy_samples(t, sdir))
                || last_target
                    .as_ref()
                    .map(|t| matches_legacy_samples(t, sdir))
                    .unwrap_or(false)
        })
        .unwrap_or(false);

    let (opened_targets, recent_files, last_target, last_active_file, favorite_files) =
        if !removed_target_keys.is_empty()
            || !removed_recent_keys.is_empty()
            || !removed_favorite_keys.is_empty()
            || prune_last_target
            || prune_last_active
            || migrate_legacy_samples_folder
        {
            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            let _ = session.store.update_and_save(|s| {
                if !removed_target_keys.is_empty() {
                    s.opened_targets.retain(|t| {
                        !removed_target_keys.contains(&path_compare_key_local(&t.path))
                    });
                }
                if migrate_legacy_samples_folder {
                    if let Some((ref sdir, ref guide)) = legacy_samples_migration {
                        let guide_str = normalize_display_path(guide);
                        let guide_target = WorkspaceTarget {
                            kind: WorkspaceKind::SingleFile,
                            path: guide_str.clone(),
                        };
                        let mut seen = HashSet::new();
                        let mut migrated = Vec::with_capacity(s.opened_targets.len());
                        for t in s.opened_targets.drain(..) {
                            let next = if matches_legacy_samples(&t, sdir) {
                                guide_target.clone()
                            } else {
                                t
                            };
                            let key = path_compare_key_local(&next.path);
                            if seen.insert(key) {
                                migrated.push(next);
                            }
                        }
                        s.opened_targets = migrated;
                        if s.last_target
                            .as_ref()
                            .map(|t| matches_legacy_samples(t, sdir))
                            .unwrap_or(false)
                        {
                            s.last_target = Some(guide_target);
                        }
                    }
                }
                if !removed_recent_keys.is_empty() {
                    s.recent_files.retain(|r| {
                        !removed_recent_keys.contains(&path_compare_key_local(&r.path))
                    });
                }
                if !removed_favorite_keys.is_empty() {
                    s.favorite_files.retain(|f| {
                        !removed_favorite_keys.contains(&path_compare_key_local(&f.path))
                    });
                }
                if prune_last_target {
                    s.last_target = s
                        .opened_targets
                        .iter()
                        .find(|t| !unavailable_keys.contains(&path_compare_key_local(&t.path)))
                        .cloned();
                }
                if prune_last_active {
                    s.last_active_file = None;
                }
            });
            let st = session.store.state();
            (
                st.opened_targets.clone(),
                st.recent_files.clone(),
                st.last_target.clone(),
                st.last_active_file.clone(),
                st.favorite_files.clone(),
            )
        } else {
            (
                raw_opened_targets,
                raw_recent_files,
                last_target,
                last_active_file,
                favorite_files,
            )
        };
    let tray_available = state.is_tray_available();

    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let pending_launch = state.peek_pending_launch_target();
    let pending_launch_token = pending_launch.as_ref().and_then(|p| p.authorized_token);
    let mut consumed_launch_token: Option<u64> = None;
    let launch_target = pending_launch.map(|p| p.path);

    // The persisted catalog is already deduplicated. Build each authorized
    // scope once instead of re-cloning every previous tree for each book.
    let mut restored_workspaces = Vec::with_capacity(opened_targets.len());
    let mut unavailable_targets = Vec::new();
    let restored = map_shelf(&opened_targets, |target| {
        let key = path_compare_key_local(&target.path);
        if state.is_request_stale(stamp) || removed_target_keys.contains(&key) {
            return None;
        }
        if unavailable_keys.contains(&key) {
            return Some(None);
        }
        Some(load_shelf_target(target))
    });
    for (target, result) in opened_targets.iter().zip(restored) {
        match result {
            Some(Some(ws)) => restored_workspaces.push(ws),
            Some(None) => unavailable_targets.push(target.clone()),
            None => {}
        }
    }

    if restored_workspaces.is_empty() && opened_targets.is_empty() {
        if let Some(target) = last_target.as_ref() {
            if shelf_target_status(target) == ShelfTargetStatus::Ready {
                if let Some(ws) = load_shelf_target(target) {
                    restored_workspaces.push(ws);
                }
            }
        }
    }

    // Install restored workspaces first so launch_target merges cleanly on top of them.
    // Do NOT pre-sync `active_scope` with a stale `active_format` before rendering the initial document.
    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        session.workspaces = restored_workspaces.clone();
        session.active = restored_workspaces.first().cloned();
        session.active_format = None;
        session.active_document_path = None;
        state.sync_active_scope(None);
    }

    if let Some(launch_path) = launch_target {
        match open_workspace_internal_with_options(
            &launch_path,
            last_active_file.as_deref(),
            false,
            stamp,
            state,
        ) {
            Ok(opened) => {
                state.clear_pending_launch_target_if_matches(&launch_path);
                if let Some(tok) = pending_launch_token {
                    state.clear_pending_launch_target_if_token(tok);
                    state.discard_authorized_target(tok);
                    consumed_launch_token = Some(tok);
                }
                let (book_tags, reading_stats, active_bookmarks) = collect_bootstrap_v140_fields(
                    state,
                    opened.document.as_ref().and_then(|d| d.path.as_deref()),
                );
                // Bootstrap never loads the offline dictionary synchronously; the frontend
                // fetches it asynchronously via `get_dictionary_info` after startup.
                return Ok(BootstrapPayload {
                    session_epoch: stamp.session_epoch,
                    theme,
                    preferences,
                    window_mode: crate::window_mode::WindowModeSnapshot::default(),
                    close_behavior,
                    raw_html_policy,
                    annotation_storage,
                    auto_check_updates,
                    remember_window_bounds,
                    dictionary_info: None,
                    app_version,
                    install_kind,
                    platform,
                    is_mobile,
                    mobile_library_root: None,
                    tray_available,
                    recent_files: opened.recent_files,
                    favorite_files: favorite_files.clone(),
                    reading_progress: collect_reading_progress_map(state),
                    book_tags,
                    book_metadata: collect_book_metadata_map(state),
                    reading_stats,
                    active_bookmarks,
                    workspace: Some(opened.workspace),
                    workspaces: opened.workspaces,
                    unavailable_targets,
                    active_document: opened.document,
                    opened_file_explicitly: opened.opened_file_explicitly,
                    active_position: opened.position,
                    samples_available,
                    bootstrap_error,
                    consumed_launch_token,
                });
            }
            Err(err) if err == STALE_REQUEST_ERR => return Err(err),
            Err(err) => {
                if state.is_request_stale(stamp) {
                    return Err(STALE_REQUEST_ERR.to_string());
                }
                state.clear_pending_launch_target_if_matches(&launch_path);
                if let Some(tok) = pending_launch_token {
                    state.clear_pending_launch_target_if_token(tok);
                    state.discard_authorized_target(tok);
                    consumed_launch_token = Some(tok);
                }
                bootstrap_error.get_or_insert(err);
            }
        }
    }

    // Mobile shows the shelf first. The guide and saved book are opened on demand.
    if !is_mobile && restored_workspaces.is_empty() {
        if let Some(target_path) = sample_guide_target {
            match open_workspace_internal_with_options(&target_path, None, false, stamp, state) {
                Ok(opened) => {
                    let (book_tags, reading_stats, active_bookmarks) =
                        collect_bootstrap_v140_fields(
                            state,
                            opened.document.as_ref().and_then(|d| d.path.as_deref()),
                        );
                    return Ok(BootstrapPayload {
                        session_epoch: stamp.session_epoch,
                        theme,
                        preferences,
                        window_mode: crate::window_mode::WindowModeSnapshot::default(),
                        close_behavior,
                        raw_html_policy,
                        annotation_storage,
                        auto_check_updates,
                        remember_window_bounds,
                        dictionary_info: None,
                        app_version,
                        install_kind,
                        platform,
                        is_mobile,
                        mobile_library_root: None,
                        tray_available,
                        recent_files: opened.recent_files,
                        favorite_files: favorite_files.clone(),
                        reading_progress: collect_reading_progress_map(state),
                        book_tags,
                        book_metadata: collect_book_metadata_map(state),
                        reading_stats,
                        active_bookmarks,
                        workspace: Some(opened.workspace),
                        workspaces: opened.workspaces,
                        unavailable_targets,
                        active_document: opened.document,
                        opened_file_explicitly: false,
                        active_position: opened.position,
                        samples_available,
                        bootstrap_error,
                        consumed_launch_token,
                    });
                }
                Err(err) if err == STALE_REQUEST_ERR => return Err(err),
                Err(err) => {
                    if bootstrap_error.is_none() {
                        bootstrap_error = Some(err);
                    }
                }
            }
        }
    }

    if !restored_workspaces.is_empty() {
        let mut chosen: Option<(ActiveWorkspace, Option<String>)> = None;

        if let Some(active_str) = last_active_file.as_deref() {
            let active_path = Path::new(active_str);
            if !is_unc_path(active_path) && active_path.exists() {
                let canonical = canonical_display_path(active_path);
                if let Some(ws) = state.find_workspace_for_document(&canonical) {
                    chosen = Some((ws, Some(normalize_display_path(&canonical))));
                }
            }
        }

        if chosen.is_none() {
            if let Some(last) = last_target.as_ref() {
                let last_path = Path::new(&last.path);
                if let Some(ws) = restored_workspaces.iter().find(|ws| {
                    ws.snapshot.kind == last.kind
                        && paths_equal(Path::new(&ws.snapshot.root_path), last_path)
                }) {
                    chosen = Some((ws.clone(), ws.snapshot.initial_file.clone()));
                }
            }
        }

        if chosen.is_none() {
            let ws = restored_workspaces
                .iter()
                .find(|w| w.snapshot.initial_file.is_some())
                .unwrap_or(&restored_workspaces[0]);
            chosen = Some((ws.clone(), ws.snapshot.initial_file.clone()));
        }

        if let Some((active_ws, preferred_file)) = chosen {
            let dialect = state.current_dialect();
            let active_doc = match preferred_file.as_deref() {
                Some(fp) if !is_mobile && Path::new(fp).exists() => {
                    let target_path = Path::new(fp);
                    let saved_position = saved_position_for_path(state, target_path);
                    match read_document_in_scope_at_position(
                        target_path,
                        saved_position.as_ref(),
                        &active_ws.scope,
                        &dialect,
                    ) {
                        Ok(doc) => Some(doc),
                        Err(err) => {
                            if bootstrap_error.is_none() {
                                bootstrap_error = Some(err.to_string());
                            }
                            None
                        }
                    }
                }
                _ => None,
            };

            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            session.workspaces = restored_workspaces;
            session.active = Some(active_ws.clone());
            session.active_format = active_doc.as_ref().map(|d| d.format);
            session.active_document_path = active_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .map(PathBuf::from);
            session.pending_relative_link = None;
            session.last_committed = stamp;
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope: active_ws.scope.clone(),
                active_format: session.active_format,
            }));

            let active_position = active_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .and_then(|p| session.store.get_position(p));
            let workspaces = snapshots_of(&session.workspaces);
            let recent_files = session.store.state().recent_files.clone();
            let favorite_files = session.store.state().favorite_files.clone();
            let reading_progress =
                collect_reading_progress_from_state(session.store.state(), &session.workspaces);
            let book_tags = session.store.state().book_tags.clone();
            let book_metadata = session.store.state().book_metadata.clone();
            let reading_stats = session.store.state().reading_stats.clone();
            let active_bookmarks = active_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .map(|p| session.store.get_bookmarks(p))
                .unwrap_or_default();
            drop(session);

            return Ok(BootstrapPayload {
                session_epoch: stamp.session_epoch,
                theme,
                preferences,
                window_mode: crate::window_mode::WindowModeSnapshot::default(),
                close_behavior,
                raw_html_policy,
                annotation_storage,
                auto_check_updates,
                remember_window_bounds,
                dictionary_info: None,
                app_version,
                install_kind,
                platform,
                is_mobile,
                mobile_library_root: None,
                tray_available,
                recent_files,
                favorite_files,
                reading_progress,
                book_tags,
                book_metadata,
                reading_stats,
                active_bookmarks,
                workspace: Some(active_ws.snapshot),
                workspaces,
                unavailable_targets,
                active_document: active_doc,
                opened_file_explicitly: false,
                active_position,
                samples_available,
                bootstrap_error,
                consumed_launch_token,
            });
        }
    }

    state.clear_active_workspace_if_current(stamp);
    let (book_tags, reading_stats, active_bookmarks) = collect_bootstrap_v140_fields(state, None);
    Ok(BootstrapPayload {
        session_epoch: stamp.session_epoch,
        theme,
        preferences,
        window_mode: crate::window_mode::WindowModeSnapshot::default(),
        close_behavior,
        raw_html_policy,
        annotation_storage,
        auto_check_updates,
        remember_window_bounds,
        dictionary_info: None,
        app_version,
        install_kind,
        platform,
        is_mobile,
        mobile_library_root: None,
        tray_available,
        recent_files,
        favorite_files,
        reading_progress: collect_reading_progress_map(state),
        book_tags,
        book_metadata: collect_book_metadata_map(state),
        reading_stats,
        active_bookmarks,
        workspace: None,
        workspaces: Vec::new(),
        unavailable_targets,
        active_document: None,
        opened_file_explicitly: false,
        active_position: None,
        samples_available,
        bootstrap_error,
        consumed_launch_token,
    })
}

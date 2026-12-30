//! Selection and authorization for portable v1/v2 restores. Paths in JSON are
//! hints only. The client may select indices of host-owned preview records.
use super::*;
use reader_core::annotations::AnnotationImport;
use reader_core::backup::{Bundle, Document, Section};
use std::collections::BTreeSet;
use std::time::SystemTime;

#[derive(Default)]
pub(crate) struct BackupInbox {
    serial: u64,
    pending: Option<Pending>,
}

struct Pending {
    bundle: Bundle,
    targets: Vec<Target>,
    rows: Vec<PreviewRow>,
    storage: AnnotationStorageMode,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum MatchKind {
    Exact,
    Revised,
    Relocated,
    Ambiguous,
    Unknown,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreviewRow {
    pub index: usize,
    pub source_path: String,
    pub book_id: String,
    pub sample: Option<String>,
    pub(super) kind: MatchKind,
    pub target: Option<usize>,
    pub candidates: Vec<usize>,
    pub parts: BTreeSet<Section>,
    pub conflicts: Vec<Section>,
    pub existing_parts: BTreeSet<Section>,
    pub added_annotations: usize,
    pub conflict_copies: usize,
    pub issue: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupPreview {
    pub token: u64,
    pub version: u32,
    pub sections: BTreeSet<Section>,
    pub targets: Vec<String>,
    pub(super) documents: Vec<PreviewRow>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Decision {
    Automatic,
    KeepLocal,
    UseBackup,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SelectionItem {
    pub index: usize,
    pub target: usize,
    pub decision: Decision,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BackupSelection {
    pub token: u64,
    pub sections: BTreeSet<Section>,
    pub(super) documents: Vec<SelectionItem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    bytes: u64,
    modified: Option<SystemTime>,
    digest: Option<String>,
}

#[derive(Clone)]
struct Target {
    path: PathBuf,
    key: String,
    name: String,
    relative: String,
    root: Option<PathBuf>,
    stamp: Stamp,
    prior: String,
}

fn stamp(path: &Path, remaining: &mut u64) -> Result<Stamp, String> {
    if is_unc_path(path)
        || !path.is_absolute()
        || !is_supported_document_file(path)
        || !canonicalize_local_path(path).is_ok_and(|actual| paths_equal(&actual, path))
    {
        return Err("目标文档路径已改变，请重新预览。".into());
    }
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("目标文档当前不可用。".into());
    }
    let digest = if *remaining > 0 && meta.len() <= *remaining {
        annotations::backup_content_id(path, remaining)
    } else {
        None
    };
    Ok(Stamp {
        bytes: meta.len(),
        modified: meta.modified().ok(),
        digest,
    })
}

// Only conflict-sensitive values need to remain unchanged. A reading timer
// advancing on the current book should not invalidate every other selection.
fn prior(state: &reader_core::PersistedState, key: &str) -> Result<String, String> {
    let favorite = state
        .favorite_files
        .iter()
        .find(|f| path_compare_key_local(&f.path) == key);
    let bytes = serde_json::to_vec(&(
        state.bookmarks.get(key),
        state.book_metadata.get(key),
        state.positions.get(key),
        favorite,
        state.book_identities.get(key),
    ))
    .map_err(|e| e.to_string())?;
    Ok(PortableDocumentBackup::content_id(&bytes))
}

fn projected_target(
    path: &Path,
    roots: &[ActiveWorkspace],
    storage: AnnotationStorageMode,
) -> Result<Option<PathBuf>, String> {
    let mut allowed = false;
    let mut parent: Option<PathBuf> = None;
    for ws in roots.iter().filter(|w| w.scope.allows_document(path)) {
        if ws.snapshot.kind == WorkspaceKind::Folder {
            let root = Path::new(&ws.snapshot.root_path);
            let rel = strip_prefix_components(path, root).ok_or("文档路径不在书架范围内。")?;
            reject_symlink_components_under(root, &rel).map_err(|e| e.to_string())?;
            if storage == AnnotationStorageMode::WorkspacePortable
                && parent
                    .as_ref()
                    .is_none_or(|p| root.components().count() > p.components().count())
            {
                parent = Some(root.to_path_buf());
            }
        }
        allowed = true;
    }
    if !allowed {
        return Err("文档已离开书架，请重新预览。".into());
    }
    Ok(parent)
}

pub(super) fn build_v2(state: &AppState, sections: BTreeSet<Section>) -> Result<Bundle, String> {
    let snapshot = state
        .session
        .lock()
        .map_err(|e| e.to_string())?
        .store
        .state()
        .clone();
    let notes = if sections.contains(&Section::Annotations) {
        annotations::collect_backup_notes(state, false)?
    } else {
        PortableBackupBundle {
            version: BACKUP_SCHEMA_VERSION,
            exported_at: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            theme: snapshot.theme,
            preferences: snapshot.preferences.clone(),
            annotation_storage: snapshot.annotation_storage,
            documents: vec![],
        }
    };
    let mut bundle = Bundle::from_records(Some(&snapshot), sections, notes);
    bundle.validate()?;
    if !bundle.documents.is_empty() {
        let roots = state.get_workspaces();
        let index = collect_workspace_file_index(state)
            .into_iter()
            .map(|file| (file.key, (file.path, file.relative_hint)))
            .collect::<HashMap<_, _>>();
        let mut budget = annotations::BACKUP_ID_BUDGET;
        for d in &mut bundle.documents {
            let Some((path, rel)) = index.get(&path_compare_key_local(&d.doc_path)) else {
                continue;
            };
            if projected_target(path, &roots, snapshot.annotation_storage).is_err() {
                continue;
            }
            d.doc_path = normalize_display_path(path);
            d.file_name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if d.relative_hint.is_empty() {
                d.relative_hint = rel.clone();
            }
            d.content_sha256 = stamp(path, &mut budget).ok().and_then(|s| s.digest);
        }
    }
    Ok(bundle)
}

// Index once per preview. A large book collection must not be re-scanned
// for each document in the backup. The full list remains available for manual selection.
#[derive(Default)]
struct TargetIndex<'a> {
    paths: HashMap<&'a str, usize>,
    hashes: HashMap<&'a str, Vec<usize>>,
    names: HashMap<&'a str, Vec<usize>>,
    relative: HashMap<&'a str, Vec<usize>>,
    ids: HashMap<&'a str, Vec<usize>>,
}

impl<'a> TargetIndex<'a> {
    fn new(targets: &'a [Target], state: &'a reader_core::PersistedState) -> Self {
        let mut index = Self::default();
        for (i, t) in targets.iter().enumerate() {
            if !t.key.trim().is_empty() {
                index.paths.insert(&t.key, i);
            }
            if !t.name.trim().is_empty() {
                index.names.entry(&t.name).or_default().push(i);
            }
            if !t.relative.trim().is_empty() {
                index.relative.entry(&t.relative).or_default().push(i);
            }
            if let Some(id) = state
                .book_identities
                .get(&t.key)
                .filter(|id| !id.book_id.trim().is_empty())
            {
                index.ids.entry(&id.book_id).or_default().push(i);
            }
            if let Some(sum) = &t.stamp.digest {
                index.hashes.entry(sum).or_default().push(i);
            }
        }
        index
    }

    fn classify(&self, doc: &Document, targets: &[Target]) -> (MatchKind, Vec<usize>) {
        let key = path_compare_key_local(&doc.doc_path);
        let digest = doc.content_sha256.as_deref();
        let matching = digest
            .and_then(|h| self.hashes.get(h))
            .map(Vec::as_slice)
            .unwrap_or_default();
        if let Some(&i) = self.paths.get(key.as_str()) {
            if digest.is_some() && digest == targets[i].stamp.digest.as_deref() {
                return (MatchKind::Exact, vec![i]);
            }
            if !matching.is_empty() {
                return (
                    MatchKind::Ambiguous,
                    std::iter::once(i)
                        .chain(matching.iter().copied())
                        .take(100)
                        .collect(),
                );
            }
            return (
                if digest.is_some() && targets[i].stamp.digest.is_some() {
                    MatchKind::Revised
                } else {
                    MatchKind::Unknown
                },
                vec![i],
            );
        }
        if !matching.is_empty() {
            return (
                if matching.len() == 1 {
                    MatchKind::Relocated
                } else {
                    MatchKind::Ambiguous
                },
                matching.iter().copied().take(100).collect(),
            );
        }
        let name = path_compare_key_local(&doc.file_name);
        let rel = path_compare_key_local(&doc.relative_hint);
        let mut hints = BTreeSet::new();
        for (index, hint) in [
            (&self.ids, doc.identity.book_id.as_str()),
            (&self.relative, rel.as_str()),
            (&self.names, name.as_str()),
        ] {
            if !hint.trim().is_empty() {
                if let Some(group) = index.get(hint) {
                    hints.extend(group.iter().copied().take(100));
                }
            }
        }
        for hint in doc
            .identity
            .known_paths
            .iter()
            .filter(|p| !p.trim().is_empty())
        {
            if let Some(i) = self.paths.get(path_compare_key_local(hint).as_str()) {
                hints.insert(*i);
            }
        }
        let kind = if hints.len() > 1 {
            MatchKind::Ambiguous
        } else {
            MatchKind::Unknown
        };
        (kind, hints.into_iter().take(100).collect())
    }
}

fn conflicts(d: &Document, t: &Target, s: &reader_core::PersistedState) -> Vec<Section> {
    let mut out = Vec::new();
    if d.position
        .as_ref()
        .zip(s.positions.get(&t.key))
        .is_some_and(|(a, b)| a != b)
    {
        out.push(Section::Positions);
    }
    if d.book_metadata
        .as_ref()
        .zip(s.book_metadata.get(&t.key))
        .is_some_and(|(a, b)| a != b)
    {
        out.push(Section::BookMetadata);
    }
    if s.bookmarks.get(&t.key).is_some_and(|local| {
        d.bookmarks
            .iter()
            .any(|m| local.iter().any(|b| b.id == m.id && b != m))
    }) {
        out.push(Section::Bookmarks);
    }
    if d.favorite.as_ref().is_some_and(|f| {
        s.favorite_files.iter().any(|old| {
            path_compare_key_local(&old.path) == t.key
                && (old.title != f.title || old.pinned_at != f.pinned_at)
        })
    }) {
        out.push(Section::Favorites);
    }
    out
}

fn import<'a>(target: &Target, doc: &'a Document) -> AnnotationImport<'a> {
    AnnotationImport {
        path: target.path.clone(),
        portable_root: target.root.clone(),
        incoming: &doc.annotations,
    }
}

fn inspect_target(
    row: &mut PreviewRow,
    d: &Document,
    t: &Target,
    local: &reader_core::PersistedState,
    state: &AppState,
) {
    use Section::*;
    row.conflicts = conflicts(d, t, local);
    row.existing_parts = row
        .parts
        .iter()
        .copied()
        .filter(|part| match part {
            Bookmarks => local.bookmarks.contains_key(&t.key),
            BookTags => local.book_tags.contains_key(&t.key),
            BookMetadata => local.book_metadata.contains_key(&t.key),
            Favorites => local
                .favorite_files
                .iter()
                .any(|f| path_compare_key_local(&f.path) == t.key),
            Positions => local.positions.contains_key(&t.key),
            ReadingStats => local.reading_stats.document_seconds.contains_key(&t.key),
            Annotations | Preferences => false,
        })
        .collect();
    row.added_annotations = 0;
    row.conflict_copies = 0;
    row.issue = None;
    if !d.annotations.is_empty() {
        match state.annotations.preview_backup_notes(&import(t, d)) {
            Ok(stats) => {
                row.added_annotations = stats.added;
                row.conflict_copies = stats.conflicts;
                if stats.existing > 0 {
                    row.existing_parts.insert(Annotations);
                }
                if stats.conflicts > 0 {
                    row.conflicts.push(Annotations);
                }
            }
            Err(e) => row.issue = Some(e.to_string()),
        }
    }
}

/// Inspect a manual mapping without changing the automatic match or consuming the token.
pub(super) fn review_target(
    token: u64,
    index: usize,
    target: usize,
    state: &AppState,
) -> Result<PreviewRow, String> {
    let (mut row, doc, dest, storage) = {
        let inbox = state.backup_inbox.lock().map_err(|e| e.to_string())?;
        if inbox.serial != token {
            return Err(EXPIRED.into());
        }
        let p = inbox.pending.as_ref().ok_or(EXPIRED)?;
        (
            p.rows.get(index).ok_or("无效的备份条目。")?.clone(),
            p.bundle.documents[index].clone(),
            p.targets.get(target).ok_or("无效的目标文档。")?.clone(),
            p.storage,
        )
    };
    let local = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let current = session.store.state();
        if storage != current.annotation_storage
            || projected_target(&dest.path, &session.workspaces, storage)? != dest.root
            || !canonicalize_local_path(&dest.path).is_ok_and(|p| paths_equal(&p, &dest.path))
            || dest.prior != prior(current, &dest.key)?
        {
            return Err(EXPIRED.into());
        }
        current.clone()
    };
    row.target = Some(target);
    inspect_target(&mut row, &doc, &dest, &local, state);
    Ok(row)
}

#[tauri::command]
pub async fn review_sync_backup_target(
    token: u64,
    index: usize,
    target: usize,
    app: AppHandle,
) -> Result<PreviewRow, String> {
    run_blocking(move || review_target(token, index, target, &app.state::<AppState>())).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageReport {
    #[serde(flatten)]
    reader: reader_core::state::StorageUsage,
    serial_cache: Option<sources::serial::cache::Usage>,
}

#[tauri::command]
pub async fn get_storage_usage(app: AppHandle) -> Result<StorageReport, String> {
    run_blocking(move || {
        let reader = app
            .state::<AppState>()
            .session
            .lock()
            .map_err(|e| e.to_string())?
            .store
            .storage_usage()
            .map_err(|e| e.to_string())?;
        let serial_cache = app.state::<sources::SourceState>().cache_usage().ok();
        Ok(StorageReport {
            reader,
            serial_cache,
        })
    })
    .await
}

fn inventory(
    state: &AppState,
    bundle: &Bundle,
    s: &reader_core::PersistedState,
) -> Result<Vec<Target>, String> {
    if bundle.documents.is_empty() {
        return Ok(vec![]);
    }
    let first: HashSet<_> = bundle
        .documents
        .iter()
        .map(|d| path_compare_key_local(&d.doc_path))
        .collect();
    let names: HashSet<_> = bundle
        .documents
        .iter()
        .map(|d| path_compare_key_local(&d.file_name))
        .collect();
    let roots = state.get_workspaces();
    let mut index = collect_workspace_file_index(state);
    index.sort_by_key(|file| (!first.contains(&file.key), !names.contains(&file.name_key)));
    let mut budget = if bundle.documents.iter().any(|d| d.content_sha256.is_some()) {
        annotations::BACKUP_ID_BUDGET
    } else {
        0
    };
    let mut targets = Vec::new();
    for file in index {
        let path = file.path;
        let key = file.key;
        let Ok(root) = projected_target(&path, &roots, s.annotation_storage) else {
            continue;
        };
        let Ok(stamp) = stamp(&path, &mut budget) else {
            continue;
        };
        let prior = prior(s, &key)?;
        targets.push(Target {
            path,
            key,
            relative: file.relative_key,
            name: file.name_key,
            root,
            stamp,
            prior,
        });
    }
    Ok(targets)
}

pub(super) fn begin_preview(state: &AppState) -> u64 {
    let mut inbox = state.backup_inbox.lock().unwrap_or_else(|e| e.into_inner());
    inbox.serial = inbox.serial.wrapping_add(1);
    inbox.pending = None;
    inbox.serial
}

const EXPIRED: &str = "备份预览已失效，请重新选择备份。";

pub(super) fn preview(bytes: &[u8], token: u64, state: &AppState) -> Result<BackupPreview, String> {
    let bundle = Bundle::decode(bytes)?;
    let local = state
        .session
        .lock()
        .map_err(|e| e.to_string())?
        .store
        .state()
        .clone();
    let targets = inventory(state, &bundle, &local)?;
    let index_by_target = TargetIndex::new(&targets, &local);
    let mut rows = Vec::new();
    let mut counts = HashMap::<usize, usize>::new();
    for (index, d) in bundle.documents.iter().enumerate() {
        let (kind, candidates) = index_by_target.classify(d, &targets);
        let target = if candidates.len() == 1 {
            Some(candidates[0])
        } else {
            None
        };
        let row = PreviewRow {
            index,
            source_path: d.doc_path.clone(),
            book_id: d.identity.book_id.clone(),
            sample: d
                .annotations
                .first()
                .map(|a| a.anchor.exact.chars().take(96).collect()),
            kind,
            target,
            candidates,
            parts: d.parts(),
            conflicts: vec![],
            existing_parts: BTreeSet::new(),
            added_annotations: 0,
            conflict_copies: 0,
            issue: None,
        };
        if let Some(i) = target {
            *counts.entry(i).or_default() += 1;
        }
        rows.push(row);
    }
    for row in &mut rows {
        // Only a unique destination has a meaningful diff. A subsequent manual
        // choice is always inspected afresh against its chosen target.
        if let Some(i) = row.target {
            if counts[&i] > 1 {
                row.kind = MatchKind::Ambiguous;
                row.target = None;
            } else {
                inspect_target(
                    row,
                    &bundle.documents[row.index],
                    &targets[i],
                    &local,
                    state,
                );
            }
        }
    }
    let result = BackupPreview {
        token,
        version: bundle.version,
        sections: bundle.sections.clone(),
        targets: targets
            .iter()
            .map(|t| normalize_display_path(&t.path))
            .collect(),
        documents: rows.clone(),
    };
    let mut inbox = state.backup_inbox.lock().map_err(|e| e.to_string())?;
    if inbox.serial != token {
        return Err(EXPIRED.into());
    }
    inbox.pending = Some(Pending {
        bundle,
        targets,
        rows,
        storage: local.annotation_storage,
    });
    Ok(result)
}

pub(super) fn cancel(token: u64, state: &AppState) -> bool {
    let mut inbox = state.backup_inbox.lock().unwrap_or_else(|e| e.into_inner());
    if token != inbox.serial {
        return false;
    }
    inbox.pending = None;
    inbox.serial = inbox.serial.wrapping_add(1);
    true
}

/// Snapshot taken under the commit lock so the UI never has to re-bootstrap a session.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RestoreResult {
    #[serde(flatten)]
    pub summary: BackupImportSummary,
    pub shelf: RefreshWorkspacesResponse,
    pub favorite_files: Vec<FavoriteEntry>,
    pub book_tags: HashMap<String, Vec<String>>,
    pub book_metadata: HashMap<String, BookCustomMeta>,
    pub reading_stats: ReadingStats,
    pub changed_positions: Vec<String>,
}

pub(super) fn apply(selection: BackupSelection, state: &AppState) -> Result<RestoreResult, String> {
    let pending = {
        let mut inbox = state.backup_inbox.lock().map_err(|e| e.to_string())?;
        if inbox.serial != selection.token {
            return Err(EXPIRED.into());
        }
        inbox.pending.take().ok_or(EXPIRED)?
    };
    let Pending {
        bundle,
        targets,
        rows,
        storage,
    } = pending;
    let parts = &selection.sections;
    if parts.is_empty()
        || !parts.is_subset(&bundle.sections)
        || selection.documents.len() > rows.len()
    {
        return Err("请选择备份中已有的分区和文档。".into());
    }
    let mut used_rows = HashSet::new();
    let mut used_targets = HashSet::new();
    let mut budget = annotations::BACKUP_ID_BUDGET;
    for choice in &selection.documents {
        let row = rows.get(choice.index).ok_or("无效的备份条目。")?;
        let target = targets.get(choice.target).ok_or("无效的目标文档。")?;
        if !used_rows.insert(choice.index) || !used_targets.insert(choice.target) {
            return Err("来源或目标重复，请逐本核对。".into());
        }
        if choice.decision == Decision::Automatic
            && (row.kind != MatchKind::Exact
                || row.target != Some(choice.target)
                || row.conflicts.iter().any(|s| parts.contains(s))
                || row.issue.is_some())
        {
            return Err("该文档需要手动核对。".into());
        }
        if row.parts.is_disjoint(parts) {
            return Err("所选文档没有对应分区。".into());
        }
        let now = if target.stamp.digest.is_some() {
            stamp(&target.path, &mut budget)?
        } else {
            stamp(&target.path, &mut 0)?
        };
        if now != target.stamp {
            return Err("预览后目标文档已变化，请重新核对。".into());
        }
    }
    // No filesystem work across user interaction. Re-read the current shelf and
    // candidate state under the session lock immediately before the transaction.
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let current = session.store.state();
    if storage != current.annotation_storage {
        return Err(EXPIRED.into());
    }
    let mut candidate = current.clone();
    if parts.contains(&Section::Preferences) {
        let prefs = bundle.preferences.as_ref().ok_or("备份缺少偏好。")?;
        candidate.set_theme(prefs.theme);
        candidate.set_preferences(prefs.reader.clone());
    }
    let mut imports = Vec::new();
    let mut reviewed_notes = HashSet::new();
    let mut positions = Vec::new();
    let mut visible = HashSet::new();
    if !used_targets.is_empty() {
        for root in &session.workspaces {
            visible.extend(root.snapshot.visible_file_keys());
        }
    }
    for choice in &selection.documents {
        let d = &bundle.documents[choice.index];
        let t = &targets[choice.target];
        if !visible.contains(&t.key)
            || projected_target(&t.path, &session.workspaces, storage)? != t.root
            || !canonicalize_local_path(&t.path).is_ok_and(|p| paths_equal(&p, &t.path))
            || t.prior != prior(current, &t.key)?
        {
            return Err("书架或本地记录已变化，请重新预览。".into());
        }
        d.merge_records(
            &mut candidate,
            &normalize_display_path(&t.path),
            parts,
            choice.decision == Decision::UseBackup,
        )?;
        if parts.contains(&Section::Annotations) && !d.annotations.is_empty() {
            if choice.decision != Decision::Automatic {
                reviewed_notes.insert(t.path.as_path());
            }
            imports.push(import(t, d));
        }
        if candidate.positions.get(&t.key) != current.positions.get(&t.key) {
            positions.push(normalize_display_path(&t.path));
        }
    }
    if parts.contains(&Section::ReadingStats) {
        let complete = bundle
            .documents
            .iter()
            .enumerate()
            .all(|(i, d)| d.reading_seconds.is_none() || used_rows.contains(&i));
        if complete {
            bundle
                .reading_stats
                .as_ref()
                .ok_or("统计分区不完整。")?
                .merge(&mut candidate.reading_stats);
        } else {
            // A partial restore cannot attribute global daily totals to the selected books.
            let added = candidate
                .reading_stats
                .document_seconds
                .iter()
                .map(|(key, value)| {
                    value.saturating_sub(
                        current
                            .reading_stats
                            .document_seconds
                            .get(key)
                            .copied()
                            .unwrap_or(0),
                    )
                })
                .fold(0u64, u64::saturating_add);
            candidate.reading_stats.total_seconds =
                candidate.reading_stats.total_seconds.saturating_add(added);
        }
    }
    let stats = state
        .annotations
        .commit_backup_with_conflict_policy(&mut session.store, candidate, &imports, |path| {
            reviewed_notes.contains(path)
        })
        .map_err(|e| e.to_string())?;
    for path in &positions {
        session.record_position_seq(position_seq_key(path), state.next_position_save_seq());
    }
    let persisted = session.store.state();
    Ok(RestoreResult {
        shelf: RefreshWorkspacesResponse {
            workspace: session.active.as_ref().map(|a| a.snapshot.clone()),
            workspaces: snapshots_of(&session.workspaces),
            unavailable_targets: unavailable_shelf_targets(&session),
            reading_progress: collect_reading_progress_from_state(persisted, &session.workspaces),
        },
        favorite_files: persisted.favorite_files.clone(),
        book_tags: persisted.book_tags.clone(),
        book_metadata: persisted.book_metadata.clone(),
        reading_stats: persisted.reading_stats.clone(),
        changed_positions: positions,
        summary: BackupImportSummary {
            theme: persisted.theme,
            preferences: persisted.preferences.clone(),
            restored_documents: used_rows.len(),
            merged_annotations: stats.added + stats.conflicts,
            conflict_copies: stats.conflicts,
            skipped_annotations: stats.skipped,
            unmatched_documents: rows.len() - used_rows.len(),
        },
    })
}

#[tauri::command]
pub async fn export_sync_backup_v2(
    sections: BTreeSet<Section>,
    window: tauri::Window,
    app: AppHandle,
) -> Result<Option<BackupExportSummary>, String> {
    let handle = app.clone();
    let (payload, count, notes, unavailable) = run_blocking(move || {
        let state = handle.state::<AppState>();
        let bundle = build_v2(&state, sections)?;
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let unavailable = unavailable_shelf_targets(&session)
            .iter()
            .filter(|t| t.kind == WorkspaceKind::Folder)
            .count();
        drop(session);
        Ok((
            bundle.encode()?,
            bundle.documents.len(),
            bundle.documents.iter().map(|d| d.annotations.len()).sum(),
            unavailable,
        ))
    })
    .await?;
    annotations::save_backup_json(window, app, payload, count, notes, unavailable).await
}

#[tauri::command]
pub async fn preview_sync_backup(
    window: tauri::Window,
    app: AppHandle,
) -> Result<Option<BackupPreview>, String> {
    let token = begin_preview(&app.state::<AppState>());
    let Some(bytes) = annotations::pick_backup_json(window, app.clone()).await? else {
        return Ok(None);
    };
    run_blocking(move || preview(&bytes, token, &app.state::<AppState>()).map(Some)).await
}

#[tauri::command]
pub async fn apply_sync_backup_selection(
    selection: BackupSelection,
    app: AppHandle,
) -> Result<RestoreResult, String> {
    run_blocking(move || apply(selection, &app.state::<AppState>())).await
}

#[tauri::command]
pub fn cancel_sync_backup_preview(token: u64, state: State<'_, AppState>) -> bool {
    cancel(token, &state)
}

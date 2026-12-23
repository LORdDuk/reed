use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::format::{is_markdown_file, is_supported_document_file};
use crate::workspace::{
    canonicalize_local_path, has_url_scheme, is_unc_path, normalize_display_path,
    path_compare_key, paths_equal, percent_decode_str, read_file_bounded,
    reject_symlink_components_under, strip_prefix_components, WorkspaceKind, WorkspaceNode,
    WorkspaceScope, WorkspaceSnapshot, MAX_DOCUMENT_BYTES,
};

pub const MAX_BACKLINK_SCAN_FILES: usize = 1_500;
pub const MAX_BACKLINK_SCAN_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_BACKLINK_ITEMS: usize = 200;
pub const MAX_BACKLINKS_PER_FILE: usize = 3;
pub const MAX_SNIPPET_CHARS: usize = 140;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BacklinkKind {
    RelativeLink,
    Wikilink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacklinkEntry {
    pub source_path: String,
    pub source_title: String,
    pub source_file_name: String,
    pub workspace_root: String,
    pub workspace_name: String,
    pub relative_path: String,
    pub line: usize,
    pub snippet: String,
    pub link_kind: BacklinkKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacklinksResponse {
    pub target_path: String,
    pub items: Vec<BacklinkEntry>,
    pub searched_files: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WikilinkResolution {
    SameDocument {
        fragment: String,
    },
    InWorkspace {
        path: PathBuf,
        workspace_root: PathBuf,
        fragment: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct IndexedDoc {
    path: PathBuf,
    path_key: String,
    file_name_lower: String,
    stem_lower: String,
    relative_posix: String,
    relative_lower: String,
    is_markdown: bool,
    ws_index: usize,
    workspace_root: PathBuf,
    workspace_name: String,
}

fn collect_workspace_docs(
    workspaces: &[(WorkspaceScope, WorkspaceSnapshot)],
) -> Vec<IndexedDoc> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (ws_index, (_scope, snap)) in workspaces.iter().enumerate() {
        let ws_root = PathBuf::from(&snap.root_path);
        let mut stack: Vec<&WorkspaceNode> = snap.tree.iter().collect();
        while let Some(node) = stack.pop() {
            if node.is_dir {
                for child in &node.children {
                    stack.push(child);
                }
                continue;
            }
            let p = PathBuf::from(&node.path);
            if is_unc_path(&p) || !is_supported_document_file(&p) {
                continue;
            }
            let key = path_compare_key(&normalize_display_path(&p));
            if !seen.insert(key.clone()) {
                continue;
            }
            let file_name_lower = p
                .file_name()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let stem_lower = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let relative_posix = if snap.kind == WorkspaceKind::Folder {
                strip_prefix_components(&p, &ws_root)
                    .map(|rel| normalize_display_path(&rel))
                    .unwrap_or_else(|| node.name.clone())
            } else {
                node.name.clone()
            };
            let relative_lower = relative_posix.to_ascii_lowercase();
            out.push(IndexedDoc {
                path: p.clone(),
                path_key: key,
                file_name_lower,
                stem_lower,
                relative_posix,
                relative_lower,
                is_markdown: is_markdown_file(&p),
                ws_index,
                workspace_root: ws_root.clone(),
                workspace_name: snap.display_name.clone(),
            });
        }
    }
    out
}

fn is_windows_drive_like(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn split_wikilink_raw(raw: &str) -> Result<(String, Option<String>), CoreError> {
    let before_pipe = raw
        .trim()
        .split_once('|')
        .map(|(left, _)| left)
        .unwrap_or(raw.trim());
    let trimmed = before_pipe.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidPath("Empty wikilink target".to_string()));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(CoreError::InvalidPath(
            "Wikilink contains control characters".to_string(),
        ));
    }
    if has_url_scheme(trimmed) || trimmed.starts_with("//") {
        return Err(CoreError::OutOfScope(trimmed.to_string()));
    }

    let (raw_path, fragment) = match trimmed.split_once('#') {
        Some((p, frag)) => {
            let decoded_frag = percent_decode_str(frag)?;
            let frag_opt = if decoded_frag.trim().is_empty() {
                None
            } else {
                Some(decoded_frag.trim().to_string())
            };
            (p, frag_opt)
        }
        None => (trimmed, None),
    };

    let decoded_path = if raw_path.is_empty() {
        String::new()
    } else {
        percent_decode_str(raw_path)?
    };
    let clean_path = decoded_path.trim().replace('\\', "/");
    if clean_path.starts_with('/') || is_windows_drive_like(&clean_path) {
        return Err(CoreError::OutOfScope(clean_path));
    }
    if Path::new(&clean_path)
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return Err(CoreError::OutOfScope(clean_path));
    }
    Ok((clean_path, fragment))
}

fn lexical_join_relative(base_dir: &Path, rel_posix: &str) -> Option<PathBuf> {
    let mut parts: Vec<Component<'_>> = base_dir.components().collect();
    for comp in Path::new(rel_posix).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => parts.push(Component::Normal(seg)),
            Component::ParentDir => {
                let last = parts.last()?;
                if matches!(last, Component::Normal(_)) {
                    parts.pop();
                } else {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    let mut out = PathBuf::new();
    for c in parts {
        out.push(c.as_os_str());
    }
    Some(out)
}

fn candidate_target_variants(raw_rel: &str) -> Vec<String> {
    let normalized = raw_rel.trim_start_matches("./").to_string();
    let mut variants = vec![normalized.clone()];
    if !is_supported_document_file(Path::new(&normalized)) {
        variants.push(format!("{normalized}.md"));
        variants.push(format!("{normalized}.mdx"));
    }
    variants
}

fn pick_best_doc_match<'a>(
    base_file: &Path,
    base_ws_index: Option<usize>,
    clean_path: &str,
    docs: &'a [IndexedDoc],
) -> Option<&'a IndexedDoc> {
    let variants_lower: Vec<String> = candidate_target_variants(clean_path)
        .into_iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();

    // 1. Exact relative path from base_file.parent()
    if let Some(base_dir) = base_file.parent() {
        for variant in &variants_lower {
            if let Some(joined) = lexical_join_relative(base_dir, variant) {
                let key = path_compare_key(&normalize_display_path(&joined));
                if let Some(found) = docs.iter().find(|d| d.path_key == key) {
                    return Some(found);
                }
            }
        }
    }

    // 2. Exact relative path from any workspace root (prefer same workspace)
    let mut ws_rel_matches: Vec<&IndexedDoc> = docs
        .iter()
        .filter(|d| variants_lower.contains(&d.relative_lower))
        .collect();
    if !ws_rel_matches.is_empty() {
        ws_rel_matches.sort_by_key(|d| {
            let same_ws = u8::from(base_ws_index != Some(d.ws_index));
            (same_ws, d.relative_lower.len(), d.relative_lower.as_str())
        });
        return ws_rel_matches.into_iter().next();
    }

    let needle_lower = clean_path.trim_start_matches("./").to_ascii_lowercase();
    let has_slash = needle_lower.contains('/');

    // 3. Exact filename match
    if !has_slash {
        let mut name_matches: Vec<&IndexedDoc> = docs
            .iter()
            .filter(|d| d.file_name_lower == needle_lower)
            .collect();
        if !name_matches.is_empty() {
            name_matches.sort_by_key(|d| {
                let same_ws = u8::from(base_ws_index != Some(d.ws_index));
                (same_ws, d.relative_lower.len(), d.relative_lower.as_str())
            });
            return name_matches.into_iter().next();
        }

        // 4. Exact stem match (prefer markdown/mdx, then same workspace, then shortest relative path)
        let mut stem_matches: Vec<&IndexedDoc> = docs
            .iter()
            .filter(|d| d.stem_lower == needle_lower)
            .collect();
        if !stem_matches.is_empty() {
            stem_matches.sort_by_key(|d| {
                let not_md = u8::from(!d.is_markdown);
                let same_ws = u8::from(base_ws_index != Some(d.ws_index));
                (
                    not_md,
                    same_ws,
                    d.relative_lower.len(),
                    d.relative_lower.as_str(),
                )
            });
            return stem_matches.into_iter().next();
        }
    }

    None
}

/// Resolve a `[[wikilink]]` target relative to `base_file` strictly across open workspaces.
pub fn resolve_wikilink_target(
    base_file: &Path,
    raw_target: &str,
    workspaces: &[(WorkspaceScope, WorkspaceSnapshot)],
) -> Result<WikilinkResolution, CoreError> {
    if is_unc_path(base_file) {
        return Err(CoreError::OutOfScope(normalize_display_path(base_file)));
    }
    let (clean_path, fragment) = split_wikilink_raw(raw_target)?;
    if clean_path.is_empty() {
        return match fragment {
            Some(frag) => Ok(WikilinkResolution::SameDocument { fragment: frag }),
            None => Err(CoreError::InvalidPath("Empty wikilink target".to_string())),
        };
    }

    let docs = collect_workspace_docs(workspaces);
    let base_key = path_compare_key(&normalize_display_path(base_file));
    let base_ws_index = docs.iter().find(|d| d.path_key == base_key).map(|d| d.ws_index);

    let Some(matched) = pick_best_doc_match(base_file, base_ws_index, &clean_path, &docs) else {
        return Err(CoreError::NotFound(format!("未找到双链目标：{clean_path}")));
    };

    let (scope, snap) = &workspaces[matched.ws_index];
    if snap.kind == WorkspaceKind::Folder {
        if let Some(rel) = strip_prefix_components(&matched.path, Path::new(&snap.root_path)) {
            reject_symlink_components_under(Path::new(&snap.root_path), &rel)?;
        }
    } else if fs::symlink_metadata(&matched.path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(CoreError::OutOfScope(normalize_display_path(&matched.path)));
    }

    let canonical = canonicalize_local_path(&matched.path)?;
    if is_unc_path(&canonical) || !canonical.is_file() || !scope.allows_document(&canonical) {
        return Err(CoreError::OutOfScope(normalize_display_path(&canonical)));
    }

    Ok(WikilinkResolution::InWorkspace {
        path: canonical,
        workspace_root: matched.workspace_root.clone(),
        fragment,
    })
}

fn truncate_snippet(raw: &str) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let head: String = chars.by_ref().take(MAX_SNIPPET_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn extract_title_from_markdown(text: &str, fallback: &str) -> String {
    let mut in_frontmatter = false;
    let mut first = true;
    let mut in_fence: Option<(char, usize)> = None;
    for line in text.lines() {
        let t = line.trim();
        if first {
            first = false;
            if t == "---" {
                in_frontmatter = true;
                continue;
            }
        } else if in_frontmatter {
            if t == "---" || t == "..." {
                in_frontmatter = false;
            }
            continue;
        }
        if let Some((fc, flen)) = in_fence {
            let count = t.chars().take_while(|&c| c == fc).count();
            if count >= flen && t[count * fc.len_utf8()..].trim().is_empty() {
                in_fence = None;
            }
            continue;
        }
        if let Some(fc) = t.chars().next().filter(|&c| c == '`' || c == '~') {
            let count = t.chars().take_while(|&c| c == fc).count();
            if count >= 3 {
                in_fence = Some((fc, count));
                continue;
            }
        }
        if let Some(rest) = t.strip_prefix("# ") {
            let heading = rest.trim();
            if !heading.is_empty() {
                return heading.to_string();
            }
        }
    }
    fallback.to_string()
}

fn strip_inline_code_spans(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let tick_start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            let tick_len = i - tick_start;
            let mut found_end = None;
            let mut j = i;
            while j < bytes.len() {
                if bytes[j] == b'`' {
                    let run_start = j;
                    while j < bytes.len() && bytes[j] == b'`' {
                        j += 1;
                    }
                    if j - run_start == tick_len {
                        found_end = Some(j);
                        break;
                    }
                } else {
                    j += 1;
                }
            }
            if let Some(end_idx) = found_end {
                out.push(' ');
                i = end_idx;
                continue;
            }
            out.push_str(&line[tick_start..i]);
        } else {
            let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&line[i..i + ch_len]);
            i += ch_len;
        }
    }
    out
}

fn extract_wikilinks_from_line(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            // Skip embeds like `![[image.png]]`
            if i > 0 && bytes[i - 1] == b'!' {
                i += 2;
                continue;
            }
            let start = i + 2;
            if let Some(rel_end) = line[start..].find("]]") {
                let inner = &line[start..start + rel_end];
                if !inner.is_empty() && !inner.contains('[') && !inner.contains('\n') {
                    out.push(inner);
                }
                i = start + rel_end + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn extract_markdown_link_dests_from_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = line.trim_start();
    // Reference link definition: `[id]: dest`
    if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
        if let Some(close_idx) = trimmed.find("]:") {
            let rest = trimmed[close_idx + 2..].trim();
            if !rest.is_empty() {
                let dest = if let Some(inner) = rest.strip_prefix('<') {
                    inner.split_once('>').map(|(d, _)| d)
                } else {
                    rest.split_whitespace().next()
                };
                if let Some(d) = dest.filter(|d| !d.is_empty()) {
                    out.push(d.to_string());
                }
            }
        }
    }

    // Inline links: `[label](dest)` (ignoring images `![alt](dest)`)
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            if i > 0 && bytes[i - 1] == b'!' {
                i += 1;
                continue;
            }
            if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                i += 2;
                continue;
            }
            let mut j = i + 1;
            let mut found_mid = None;
            while j + 1 < bytes.len() {
                if bytes[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if bytes[j] == b']' && bytes[j + 1] == b'(' {
                    found_mid = Some(j + 2);
                    break;
                }
                if bytes[j] == b'\n' {
                    break;
                }
                j += 1;
            }
            if let Some(dest_start) = found_mid {
                let rest = &line[dest_start..];
                let dest_opt = if let Some(after_lt) = rest.strip_prefix('<') {
                    after_lt.split_once('>').map(|(d, _)| (d, d.len() + 2))
                } else {
                    let mut depth = 0usize;
                    let mut end = None;
                    for (idx, ch) in rest.char_indices() {
                        if ch == '(' {
                            depth += 1;
                        } else if ch == ')' {
                            if depth == 0 {
                                end = Some(idx);
                                break;
                            }
                            depth -= 1;
                        } else if ch.is_whitespace() && depth == 0 {
                            end = Some(idx);
                            break;
                        }
                    }
                    end.map(|e| (&rest[..e], e + 1))
                };
                if let Some((dest, consumed)) = dest_opt {
                    let clean = dest.trim();
                    if !clean.is_empty() {
                        out.push(clean.to_string());
                    }
                    i = dest_start + consumed;
                    continue;
                }
            }
        }
        i += 1;
    }

    out
}

fn relative_link_matches_target(
    source_file: &Path,
    raw_dest: &str,
    target_key: &str,
) -> bool {
    let trimmed = raw_dest.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("//")
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || has_url_scheme(trimmed)
        || is_windows_drive_like(trimmed)
    {
        return false;
    }
    let without_hash = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = without_hash.split('?').next().unwrap_or(without_hash);
    if without_query.is_empty() {
        return false;
    }
    let Ok(decoded) = percent_decode_str(without_query) else {
        return false;
    };
    let clean_rel = decoded.replace('\\', "/");
    if clean_rel.starts_with('/') || is_windows_drive_like(&clean_rel) {
        return false;
    }
    let Some(base_dir) = source_file.parent() else {
        return false;
    };
    let Some(joined) = lexical_join_relative(base_dir, &clean_rel) else {
        return false;
    };
    path_compare_key(&normalize_display_path(&joined)) == target_key
}

/// Find all Markdown/MDX documents across open workspaces that link to `target_path`
/// via standard relative links or `[[wikilinks]]`.
pub fn find_backlinks(
    target_path: &Path,
    workspaces: &[(WorkspaceScope, WorkspaceSnapshot)],
) -> Result<BacklinksResponse, CoreError> {
    let canonical_target = canonicalize_local_path(target_path)?;
    let target_display = normalize_display_path(&canonical_target);
    let target_key = path_compare_key(&target_display);
    let docs = collect_workspace_docs(workspaces);

    let mut items = Vec::new();
    let mut searched_files = 0usize;
    let mut scanned_bytes = 0u64;
    let mut truncated = false;

    for doc in &docs {
        if !doc.is_markdown {
            continue;
        }
        if paths_equal(&doc.path, &canonical_target) || doc.path_key == target_key {
            continue;
        }
        if searched_files >= MAX_BACKLINK_SCAN_FILES || scanned_bytes >= MAX_BACKLINK_SCAN_BYTES {
            truncated = true;
            break;
        }
        if items.len() >= MAX_BACKLINK_ITEMS {
            truncated = true;
            break;
        }

        let (scope, snap) = &workspaces[doc.ws_index];
        if snap.kind == WorkspaceKind::Folder {
            if let Some(rel) = strip_prefix_components(&doc.path, Path::new(&snap.root_path)) {
                if reject_symlink_components_under(Path::new(&snap.root_path), &rel).is_err() {
                    continue;
                }
            }
        } else if fs::symlink_metadata(&doc.path).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        if !scope.allows_markdown(&doc.path) {
            continue;
        }
        let Ok(bytes) = read_file_bounded(&doc.path, MAX_DOCUMENT_BYTES) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        scanned_bytes = scanned_bytes.saturating_add(text.len() as u64);
        searched_files += 1;

        let fallback_title = doc
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| doc.relative_posix.clone());
        let mut source_title: Option<String> = None;
        let mut hits_in_file = 0usize;

        let mut in_frontmatter = false;
        let mut first_line = true;
        let mut in_fence: Option<(char, usize)> = None;

        for (idx, raw_line) in text.lines().enumerate() {
            if hits_in_file >= MAX_BACKLINKS_PER_FILE || items.len() >= MAX_BACKLINK_ITEMS {
                if items.len() >= MAX_BACKLINK_ITEMS {
                    truncated = true;
                }
                break;
            }
            let trimmed = raw_line.trim();
            if first_line {
                first_line = false;
                if trimmed == "---" {
                    in_frontmatter = true;
                    continue;
                }
            } else if in_frontmatter {
                if trimmed == "---" || trimmed == "..." {
                    in_frontmatter = false;
                }
                continue;
            }
            if let Some((fc, flen)) = in_fence {
                let count = trimmed.chars().take_while(|&c| c == fc).count();
                if count >= flen && trimmed[count * fc.len_utf8()..].trim().is_empty() {
                    in_fence = None;
                }
                continue;
            }
            if let Some(fc) = trimmed.chars().next().filter(|&c| c == '`' || c == '~') {
                let count = trimmed.chars().take_while(|&c| c == fc).count();
                if count >= 3 {
                    in_fence = Some((fc, count));
                    continue;
                }
            }

            if !raw_line.contains('[') {
                continue;
            }

            let cleaned_line = strip_inline_code_spans(raw_line);
            let mut matched_kind: Option<BacklinkKind> = None;

            for raw_wiki in extract_wikilinks_from_line(&cleaned_line) {
                if let Ok((clean_path, _frag)) = split_wikilink_raw(raw_wiki) {
                    if !clean_path.is_empty() {
                        if let Some(resolved_doc) =
                            pick_best_doc_match(&doc.path, Some(doc.ws_index), &clean_path, &docs)
                        {
                            if resolved_doc.path_key == target_key {
                                matched_kind = Some(BacklinkKind::Wikilink);
                                break;
                            }
                        }
                    }
                }
            }

            if matched_kind.is_none() {
                for dest in extract_markdown_link_dests_from_line(&cleaned_line) {
                    if relative_link_matches_target(&doc.path, &dest, &target_key) {
                        matched_kind = Some(BacklinkKind::RelativeLink);
                        break;
                    }
                }
            }

            if let Some(kind) = matched_kind {
                let title = source_title
                    .get_or_insert_with(|| extract_title_from_markdown(&text, &fallback_title))
                    .clone();
                let source_file_name = doc
                    .path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                items.push(BacklinkEntry {
                    source_path: normalize_display_path(&doc.path),
                    source_title: title,
                    source_file_name,
                    workspace_root: normalize_display_path(&doc.workspace_root),
                    workspace_name: doc.workspace_name.clone(),
                    relative_path: doc.relative_posix.clone(),
                    line: idx + 1,
                    snippet: truncate_snippet(raw_line),
                    link_kind: kind,
                });
                hits_in_file += 1;
            }
        }
    }

    items.sort_by(|a, b| {
        a.workspace_name
            .cmp(&b.workspace_name)
            .then_with(|| a.relative_path.cmp(&b.relative_path))
            .then_with(|| a.line.cmp(&b.line))
    });

    Ok(BacklinksResponse {
        target_path: target_display,
        items,
        searched_files,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{canonical_display_path, open_target};
    use tempfile::TempDir;

    fn make_workspace(dir: &Path) -> Vec<(WorkspaceScope, WorkspaceSnapshot)> {
        let snap = open_target(dir).expect("open workspace");
        let scope = WorkspaceScope::from_snapshot(&snap).expect("scope");
        vec![(scope, snap)]
    }

    #[test]
    fn resolves_wikilinks_and_rejects_traversal() {
        let temp = TempDir::new().unwrap();
        let sub = temp.path().join("guides");
        fs::create_dir_all(&sub).unwrap();
        let note_a = temp.path().join("index.md");
        let note_b = sub.join("arch.md");
        let pdf_c = temp.path().join("manual.pdf");
        fs::write(&note_a, "# Index\nSee [[arch#Design|架构]]\n").unwrap();
        fs::write(&note_b, "# Arch\nBack to [home](../index.md)\n").unwrap();
        fs::write(&pdf_c, b"%PDF-1.4\n%%EOF\n").unwrap();

        let ws = make_workspace(temp.path());

        match resolve_wikilink_target(&note_a, "arch#Design|架构", &ws).unwrap() {
            WikilinkResolution::InWorkspace { path, fragment, .. } => {
                assert!(paths_equal(&path, &canonical_display_path(&note_b)));
                assert_eq!(fragment.as_deref(), Some("Design"));
            }
            _ => panic!("expected in-workspace resolution"),
        }

        match resolve_wikilink_target(&note_a, "#Local", &ws).unwrap() {
            WikilinkResolution::SameDocument { fragment } => {
                assert_eq!(fragment, "Local");
            }
            _ => panic!("expected same-document resolution"),
        }

        match resolve_wikilink_target(&note_a, "manual.pdf", &ws).unwrap() {
            WikilinkResolution::InWorkspace { path, .. } => {
                assert!(paths_equal(&path, &canonical_display_path(&pdf_c)));
            }
            _ => panic!("expected pdf resolution"),
        }

        assert!(resolve_wikilink_target(&note_a, "../outside.md", &ws).is_err());
        assert!(resolve_wikilink_target(&note_a, "javascript:alert(1)", &ws).is_err());
        assert!(resolve_wikilink_target(&note_a, "//evil.com/note", &ws).is_err());
        assert!(resolve_wikilink_target(&note_a, "C:/Windows/win.ini", &ws).is_err());
    }

    #[test]
    fn finds_relative_and_wikilink_backlinks_ignoring_code_images_and_self() {
        let temp = TempDir::new().unwrap();
        let sub = temp.path().join("sub");
        fs::create_dir_all(&sub).unwrap();
        let target = temp.path().join("target.md");
        let wiki_src = temp.path().join("wiki-src.md");
        let rel_src = sub.join("rel-src.md");
        let ignored = temp.path().join("ignored.md");

        fs::write(&target, "# Target\nSelf [[target]] ignored.\n").unwrap();
        fs::write(
            &wiki_src,
            "---\ntitle: Meta\n---\n# Wiki Source\nMention [[target#sec|别名]] here.\n",
        )
        .unwrap();
        fs::write(
            &rel_src,
            "# Rel Source\nRead [this](../target.md#sec) for details.\n",
        )
        .unwrap();
        fs::write(
            &ignored,
            "# Ignored\nInline `[[target]]` and image ![pic](target.md) and embed ![[target]].\n```\n[[target]]\n[x](target.md)\n```\n",
        )
        .unwrap();

        let ws = make_workspace(temp.path());
        let resp = find_backlinks(&target, &ws).unwrap();
        assert_eq!(resp.items.len(), 2);
        assert!(resp
            .items
            .iter()
            .any(|i| i.link_kind == BacklinkKind::Wikilink && i.source_title == "Wiki Source" && i.line == 5));
        assert!(resp
            .items
            .iter()
            .any(|i| i.link_kind == BacklinkKind::RelativeLink && i.source_title == "Rel Source" && i.line == 2));
    }
}

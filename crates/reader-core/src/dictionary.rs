use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use flate2::read::{DeflateDecoder, GzDecoder};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::plaintext::decode_text_bytes;
use crate::workspace::{canonicalize_local_path, is_unc_path, normalize_display_path, read_file_bounded};

pub const MAX_DICTIONARY_QUERY_CHARS: usize = 120;
const MAX_IFO_BYTES: u64 = 256 * 1024;
const MAX_IDX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DICT_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PLAIN_DICT_FALLBACK_BYTES: u64 = 64 * 1024 * 1024;
const MAX_GLOSSARY_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DICTIONARY_ENTRIES: usize = 500_000;
const MAX_ENTRY_BYTES: usize = 64 * 1024;
const MAX_RESULTS: usize = 8;
const MAX_SUGGESTIONS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DictionaryFormat {
    Stardict,
    Tsv,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryInfo {
    pub name: String,
    pub path: String,
    pub format: DictionaryFormat,
    pub entry_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryEntry {
    pub word: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phonetic: Option<String>,
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryLookupResponse {
    pub configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_name: Option<String>,
    pub query: String,
    pub entries: Vec<DictionaryEntry>,
    pub suggestions: Vec<String>,
}

#[derive(Debug)]
struct GlossaryItem {
    word: String,
    lower: String,
    phonetic: Option<String>,
    definition: String,
}

#[derive(Debug)]
struct StarDictIndexEntry {
    word: String,
    lower: String,
    offset: u64,
    size: u32,
}

#[derive(Debug)]
struct DictZipMeta {
    data_start: u64,
    chunk_len: u64,
    chunk_offsets: Vec<u64>,
}

#[derive(Debug)]
enum DictPayload {
    PlainFile(PathBuf),
    DictZip { path: PathBuf, meta: DictZipMeta },
    PlainGzipFallback { data: Vec<u8> },
}

#[derive(Debug)]
enum DictionaryBackend {
    Glossary {
        entries: Vec<GlossaryItem>,
        exact_map: HashMap<String, Vec<usize>>,
        sorted_lower: Vec<(String, String)>,
    },
    StarDict {
        entries: Vec<StarDictIndexEntry>,
        sorted_indices: Vec<usize>,
        exact_map: HashMap<String, Vec<usize>>,
        same_type_sequence: Option<String>,
        payload: DictPayload,
    },
}

#[derive(Debug)]
pub struct LoadedDictionary {
    info: DictionaryInfo,
    backend: DictionaryBackend,
}

impl LoadedDictionary {
    pub fn info(&self) -> &DictionaryInfo {
        &self.info
    }

    pub fn lookup(&self, raw_query: &str) -> DictionaryLookupResponse {
        let query = normalize_query(raw_query);
        if query.is_empty() {
            return DictionaryLookupResponse {
                configured: true,
                dictionary_name: Some(self.info.name.clone()),
                query: String::new(),
                entries: Vec::new(),
                suggestions: Vec::new(),
            };
        }

        let lower = query.to_lowercase();
        let mut candidates = vec![lower.clone()];
        for stem in english_inflection_candidates(&lower) {
            if !candidates.contains(&stem) {
                candidates.push(stem);
            }
        }

        let mut found: Vec<DictionaryEntry> = Vec::new();
        for cand in &candidates {
            found = self.lookup_exact_lower(cand);
            if !found.is_empty() {
                break;
            }
        }

        let suggestions = if found.is_empty() {
            self.prefix_suggestions(&lower, MAX_SUGGESTIONS)
        } else {
            Vec::new()
        };

        DictionaryLookupResponse {
            configured: true,
            dictionary_name: Some(self.info.name.clone()),
            query,
            entries: found,
            suggestions,
        }
    }

    fn lookup_exact_lower(&self, lower: &str) -> Vec<DictionaryEntry> {
        match &self.backend {
            DictionaryBackend::Glossary {
                entries, exact_map, ..
            } => {
                let Some(indices) = exact_map.get(lower) else {
                    return Vec::new();
                };
                indices
                    .iter()
                    .take(MAX_RESULTS)
                    .filter_map(|&idx| entries.get(idx))
                    .map(|item| DictionaryEntry {
                        word: item.word.clone(),
                        phonetic: item.phonetic.clone(),
                        definition: item.definition.clone(),
                    })
                    .collect()
            }
            DictionaryBackend::StarDict {
                entries,
                exact_map,
                same_type_sequence,
                payload,
                ..
            } => {
                let Some(indices) = exact_map.get(lower) else {
                    return Vec::new();
                };
                let mut out = Vec::new();
                for &idx in indices.iter().take(MAX_RESULTS) {
                    let Some(entry) = entries.get(idx) else {
                        continue;
                    };
                    if let Ok(raw_bytes) = read_stardict_entry_bytes(payload, entry.offset, entry.size)
                    {
                        if let Some((phonetic, definition)) =
                            parse_stardict_entry_data(&raw_bytes, same_type_sequence.as_deref())
                        {
                            out.push(DictionaryEntry {
                                word: entry.word.clone(),
                                phonetic,
                                definition,
                            });
                        }
                    }
                }
                out
            }
        }
    }

    fn prefix_suggestions(&self, prefix_lower: &str, limit: usize) -> Vec<String> {
        if prefix_lower.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut seen = HashMap::<String, ()>::new();

        match &self.backend {
            DictionaryBackend::Glossary { sorted_lower, .. } => {
                let start = sorted_lower.partition_point(|(k, _)| k.as_str() < prefix_lower);
                for (k, word) in sorted_lower.iter().skip(start) {
                    if !k.starts_with(prefix_lower) {
                        break;
                    }
                    if seen.insert(k.clone(), ()).is_none() {
                        out.push(word.clone());
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
            }
            DictionaryBackend::StarDict {
                entries,
                sorted_indices,
                ..
            } => {
                let start = sorted_indices.partition_point(|&idx| {
                    entries
                        .get(idx)
                        .is_some_and(|e| e.lower.as_str() < prefix_lower)
                });
                for &idx in sorted_indices.iter().skip(start) {
                    let Some(e) = entries.get(idx) else {
                        continue;
                    };
                    if !e.lower.starts_with(prefix_lower) {
                        break;
                    }
                    if seen.insert(e.lower.clone(), ()).is_none() {
                        out.push(e.word.clone());
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
            }
        }
        out
    }
}

fn reject_symlink_or_unc(path: &Path) -> Result<PathBuf, CoreError> {
    if is_unc_path(path) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|_| CoreError::NotFound(normalize_display_path(path)))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let canonical = canonicalize_local_path(path)?;
    if is_unc_path(&canonical) || !canonical.is_file() {
        return Err(CoreError::OutOfScope(normalize_display_path(&canonical)));
    }
    Ok(canonical)
}

/// Load a local offline dictionary (`.ifo` StarDict, `.tsv`/`.txt` glossary, or `.json` glossary).
pub fn load_local_dictionary(path: &Path) -> Result<LoadedDictionary, CoreError> {
    let canonical = reject_symlink_or_unc(path)?;
    let ext = canonical
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "ifo" => load_stardict_dictionary(&canonical),
        "tsv" | "txt" => load_tsv_dictionary(&canonical),
        "json" => load_json_dictionary(&canonical),
        _ => Err(CoreError::InvalidPath(format!(
            "不支持的词典格式：.{ext}（支持 StarDict .ifo、.tsv、.txt、.json）"
        ))),
    }
}

fn normalize_query(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | '(' | ')' | '[' | ']'
                        | '{' | '}' | '“' | '”' | '‘' | '’' | '，' | '。' | '；' | '：'
                        | '！' | '？' | '（' | '）' | '【' | '】' | '《' | '》' | '、'
                )
        });
    trimmed.chars().take(MAX_DICTIONARY_QUERY_CHARS).collect()
}

fn english_inflection_candidates(lower: &str) -> Vec<String> {
    let mut cands = Vec::new();
    let stripped = lower
        .strip_suffix("'s")
        .or_else(|| lower.strip_suffix("’s"))
        .unwrap_or(lower);
    if stripped != lower && !stripped.is_empty() {
        cands.push(stripped.to_string());
    }
    let w = stripped;
    if w.len() >= 4 && w.ends_with("ies") {
        cands.push(format!("{}y", &w[..w.len() - 3]));
    }
    if w.len() >= 4 && w.ends_with("ied") {
        cands.push(format!("{}y", &w[..w.len() - 3]));
    }
    if w.len() >= 4 && w.ends_with("es") {
        cands.push(w[..w.len() - 2].to_string());
    }
    if w.len() >= 3 && w.ends_with('s') && !w.ends_with("ss") {
        cands.push(w[..w.len() - 1].to_string());
    }
    if w.len() >= 4 && w.ends_with("ed") {
        let base = &w[..w.len() - 2];
        cands.push(base.to_string());
        cands.push(format!("{base}e"));
        if base.len() >= 3 && base.as_bytes()[base.len() - 1] == base.as_bytes()[base.len() - 2] {
            cands.push(base[..base.len() - 1].to_string());
        }
    }
    if w.len() >= 5 && w.ends_with("ing") {
        let base = &w[..w.len() - 3];
        cands.push(base.to_string());
        cands.push(format!("{base}e"));
        if base.len() >= 3 && base.as_bytes()[base.len() - 1] == base.as_bytes()[base.len() - 2] {
            cands.push(base[..base.len() - 1].to_string());
        }
    }
    if w.len() >= 4 && w.ends_with("er") {
        let base = &w[..w.len() - 2];
        cands.push(base.to_string());
        cands.push(format!("{base}e"));
    }
    if w.len() >= 5 && w.ends_with("est") {
        let base = &w[..w.len() - 3];
        cands.push(base.to_string());
        cands.push(format!("{base}e"));
    }
    cands
}

fn build_glossary_backend(items: Vec<GlossaryItem>) -> DictionaryBackend {
    let mut exact_map: HashMap<String, Vec<usize>> = HashMap::new();
    let mut sorted_lower: Vec<(String, String)> = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        exact_map.entry(item.lower.clone()).or_default().push(idx);
        sorted_lower.push((item.lower.clone(), item.word.clone()));
    }
    sorted_lower.sort_by(|a, b| a.0.cmp(&b.0));
    DictionaryBackend::Glossary {
        entries: items,
        exact_map,
        sorted_lower,
    }
}

fn load_tsv_dictionary(path: &Path) -> Result<LoadedDictionary, CoreError> {
    let bytes = read_file_bounded(path, MAX_GLOSSARY_FILE_BYTES)?;
    let (decoded, _) = decode_text_bytes(&bytes);
    let mut items = Vec::new();
    for raw_line in decoded.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 2 {
            continue;
        }
        let word = parts[0].trim();
        if word.is_empty() {
            continue;
        }
        let (phonetic, def_raw) = if parts.len() >= 3 && !parts[1].trim().is_empty() {
            (Some(parts[1].trim().to_string()), parts[2..].join("\t"))
        } else {
            (None, parts[1..].join("\t"))
        };
        let definition = def_raw.replace("\\n", "\n").trim().to_string();
        if definition.is_empty() {
            continue;
        }
        items.push(GlossaryItem {
            word: word.to_string(),
            lower: word.to_lowercase(),
            phonetic,
            definition,
        });
        if items.len() >= MAX_DICTIONARY_ENTRIES {
            break;
        }
    }

    if items.is_empty() {
        return Err(CoreError::Render(
            "词库文件中未解析到有效词条（格式：词条<Tab>释义）。".to_string(),
        ));
    }
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "离线词典".to_string());
    let entry_count = items.len();
    Ok(LoadedDictionary {
        info: DictionaryInfo {
            name,
            path: normalize_display_path(path),
            format: DictionaryFormat::Tsv,
            entry_count,
        },
        backend: build_glossary_backend(items),
    })
}

#[derive(Deserialize)]
struct JsonGlossaryRecord {
    word: String,
    #[serde(default)]
    phonetic: Option<String>,
    definition: String,
}

fn load_json_dictionary(path: &Path) -> Result<LoadedDictionary, CoreError> {
    let bytes = read_file_bounded(path, MAX_GLOSSARY_FILE_BYTES)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|err| CoreError::Render(format!("JSON 词典解析失败：{err}")))?;

    let mut items = Vec::new();
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let word = k.trim();
                let def_opt = match v {
                    serde_json::Value::String(s) => Some(s),
                    _ => None,
                };
                if word.is_empty() {
                    continue;
                }
                if let Some(def) = def_opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                    items.push(GlossaryItem {
                        word: word.to_string(),
                        lower: word.to_lowercase(),
                        phonetic: None,
                        definition: def,
                    });
                }
                if items.len() >= MAX_DICTIONARY_ENTRIES {
                    break;
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for elem in arr {
                if let Ok(rec) = serde_json::from_value::<JsonGlossaryRecord>(elem) {
                    let word = rec.word.trim();
                    let def = rec.definition.trim();
                    if word.is_empty() || def.is_empty() {
                        continue;
                    }
                    items.push(GlossaryItem {
                        word: word.to_string(),
                        lower: word.to_lowercase(),
                        phonetic: rec
                            .phonetic
                            .map(|p| p.trim().to_string())
                            .filter(|p| !p.is_empty()),
                        definition: def.to_string(),
                    });
                    if items.len() >= MAX_DICTIONARY_ENTRIES {
                        break;
                    }
                }
            }
        }
        _ => {
            return Err(CoreError::Render(
                "JSON 词典必须是对象 {word: def} 或词条数组。".to_string(),
            ));
        }
    }

    if items.is_empty() {
        return Err(CoreError::Render("JSON 词典中未找到有效词条。".to_string()));
    }
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "JSON 离线词典".to_string());
    let entry_count = items.len();
    Ok(LoadedDictionary {
        info: DictionaryInfo {
            name,
            path: normalize_display_path(path),
            format: DictionaryFormat::Json,
            entry_count,
        },
        backend: build_glossary_backend(items),
    })
}

fn load_stardict_dictionary(ifo_path: &Path) -> Result<LoadedDictionary, CoreError> {
    let ifo_bytes = read_file_bounded(ifo_path, MAX_IFO_BYTES)?;
    let (ifo_text, _) = decode_text_bytes(&ifo_bytes);
    if !ifo_text.starts_with("StarDict's dict ifo file") {
        return Err(CoreError::Render(
            "不是有效的 StarDict .ifo 词典描述文件。".to_string(),
        ));
    }

    let mut bookname: Option<String> = None;
    let mut idx_offset_bits: u32 = 32;
    let mut same_type_sequence: Option<String> = None;
    for line in ifo_text.lines().skip(1) {
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let k = key.trim();
        let v = val.trim();
        match k {
            "bookname" if !v.is_empty() => bookname = Some(v.to_string()),
            "idxoffsetbits" => {
                if let Ok(bits) = v.parse::<u32>() {
                    if bits == 32 || bits == 64 {
                        idx_offset_bits = bits;
                    } else {
                        return Err(CoreError::Render(format!(
                            "不支持的 StarDict idxoffsetbits：{bits}"
                        )));
                    }
                }
            }
            "sametypesequence" if !v.is_empty() => same_type_sequence = Some(v.to_string()),
            _ => {}
        }
    }

    let parent = ifo_path
        .parent()
        .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(ifo_path)))?;
    let stem = ifo_path
        .file_stem()
        .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(ifo_path)))?;
    let stem_str = stem.to_string_lossy();

    let idx_path = reject_symlink_or_unc(&parent.join(format!("{stem_str}.idx")))?;
    let idx_bytes = read_file_bounded(&idx_path, MAX_IDX_BYTES)?;
    let entries = parse_stardict_idx(&idx_bytes, idx_offset_bits)?;
    if entries.is_empty() {
        return Err(CoreError::Render("StarDict .idx 索引为空。".to_string()));
    }

    let dz_candidate = parent.join(format!("{stem_str}.dict.dz"));
    let dict_candidate = parent.join(format!("{stem_str}.dict"));
    let payload = if fs::symlink_metadata(&dz_candidate).is_ok() {
        let dz_path = reject_symlink_or_unc(&dz_candidate)?;
        let dz_size = fs::metadata(&dz_path)?.len();
        if dz_size > MAX_DICT_FILE_BYTES {
            return Err(CoreError::FileTooLarge {
                path: normalize_display_path(&dz_path),
                size_bytes: dz_size,
                limit_bytes: MAX_DICT_FILE_BYTES,
            });
        }
        if let Some(meta) = parse_dictzip_header(&dz_path)? {
            DictPayload::DictZip { path: dz_path, meta }
        } else {
            let mut file = File::open(&dz_path)?;
            let mut decoder = GzDecoder::new(&mut file).take(MAX_PLAIN_DICT_FALLBACK_BYTES + 1);
            let mut data = Vec::new();
            decoder.read_to_end(&mut data)?;
            if data.len() as u64 > MAX_PLAIN_DICT_FALLBACK_BYTES {
                return Err(CoreError::FileTooLarge {
                    path: normalize_display_path(&dz_path),
                    size_bytes: data.len() as u64,
                    limit_bytes: MAX_PLAIN_DICT_FALLBACK_BYTES,
                });
            }
            DictPayload::PlainGzipFallback { data }
        }
    } else if fs::symlink_metadata(&dict_candidate).is_ok() {
        let dict_path = reject_symlink_or_unc(&dict_candidate)?;
        let dict_size = fs::metadata(&dict_path)?.len();
        if dict_size > MAX_DICT_FILE_BYTES {
            return Err(CoreError::FileTooLarge {
                path: normalize_display_path(&dict_path),
                size_bytes: dict_size,
                limit_bytes: MAX_DICT_FILE_BYTES,
            });
        }
        DictPayload::PlainFile(dict_path)
    } else {
        return Err(CoreError::NotFound(
            "未找到同名 .dict 或 .dict.dz 数据文件。".to_string(),
        ));
    };

    let mut exact_map: HashMap<String, Vec<usize>> = HashMap::new();
    let mut sorted_indices: Vec<usize> = (0..entries.len()).collect();
    for (idx, entry) in entries.iter().enumerate() {
        exact_map.entry(entry.lower.clone()).or_default().push(idx);
    }
    sorted_indices.sort_by(|&a, &b| entries[a].lower.cmp(&entries[b].lower));

    let entry_count = entries.len();
    let name = bookname.unwrap_or_else(|| stem_str.into_owned());
    Ok(LoadedDictionary {
        info: DictionaryInfo {
            name,
            path: normalize_display_path(ifo_path),
            format: DictionaryFormat::Stardict,
            entry_count,
        },
        backend: DictionaryBackend::StarDict {
            entries,
            sorted_indices,
            exact_map,
            same_type_sequence,
            payload,
        },
    })
}

fn parse_stardict_idx(bytes: &[u8], offset_bits: u32) -> Result<Vec<StarDictIndexEntry>, CoreError> {
    let offset_bytes = if offset_bits == 64 { 8usize } else { 4usize };
    let mut pos = 0usize;
    let mut entries = Vec::new();
    while pos < bytes.len() && entries.len() < MAX_DICTIONARY_ENTRIES {
        let Some(rel_nul) = bytes[pos..].iter().position(|&b| b == 0) else {
            break;
        };
        let word_slice = &bytes[pos..pos + rel_nul];
        pos += rel_nul + 1;
        if pos + offset_bytes + 4 > bytes.len() {
            return Err(CoreError::Render("StarDict .idx 索引数据截断。".to_string()));
        }
        let offset = if offset_bytes == 8 {
            u64::from_be_bytes([
                bytes[pos],
                bytes[pos + 1],
                bytes[pos + 2],
                bytes[pos + 3],
                bytes[pos + 4],
                bytes[pos + 5],
                bytes[pos + 6],
                bytes[pos + 7],
            ])
        } else {
            u32::from_be_bytes([
                bytes[pos],
                bytes[pos + 1],
                bytes[pos + 2],
                bytes[pos + 3],
            ]) as u64
        };
        pos += offset_bytes;
        let size = u32::from_be_bytes([
            bytes[pos],
            bytes[pos + 1],
            bytes[pos + 2],
            bytes[pos + 3],
        ]);
        pos += 4;
        let word = String::from_utf8_lossy(word_slice).trim().to_string();
        if word.is_empty() {
            continue;
        }
        let lower = word.to_lowercase();
        entries.push(StarDictIndexEntry {
            word,
            lower,
            offset,
            size,
        });
    }
    Ok(entries)
}

fn parse_dictzip_header(path: &Path) -> Result<Option<DictZipMeta>, CoreError> {
    let mut file = File::open(path)?;
    let mut fixed = [0u8; 10];
    if file.read_exact(&mut fixed).is_err() {
        return Ok(None);
    }
    if fixed[0] != 0x1F || fixed[1] != 0x8B || fixed[2] != 8 {
        return Err(CoreError::Render("无效的 .dict.dz (GZIP) 文件头。".to_string()));
    }
    let flg = fixed[3];
    if (flg & 0x04) == 0 {
        return Ok(None);
    }
    let mut xlen_buf = [0u8; 2];
    file.read_exact(&mut xlen_buf)?;
    let xlen = u16::from_le_bytes(xlen_buf) as usize;
    if xlen > 256 * 1024 {
        return Err(CoreError::Render("dictzip FEXTRA 头部过大。".to_string()));
    }
    let mut extra = vec![0u8; xlen];
    file.read_exact(&mut extra)?;

    // Parse subfields for `RA` (dictzip random access table).
    let mut ra_payload: Option<&[u8]> = None;
    let mut i = 0usize;
    while i + 4 <= extra.len() {
        let si1 = extra[i];
        let si2 = extra[i + 1];
        let slen = u16::from_le_bytes([extra[i + 2], extra[i + 3]]) as usize;
        i += 4;
        if i + slen > extra.len() {
            break;
        }
        if si1 == b'R' && si2 == b'A' {
            ra_payload = Some(&extra[i..i + slen]);
            break;
        }
        i += slen;
    }

    let Some(ra) = ra_payload else {
        return Ok(None);
    };
    if ra.len() < 6 {
        return Ok(None);
    }
    let ver = u16::from_le_bytes([ra[0], ra[1]]);
    let chlen = u16::from_le_bytes([ra[2], ra[3]]) as u64;
    let chcnt = u16::from_le_bytes([ra[4], ra[5]]) as usize;
    if ver != 1 || chlen == 0 || chcnt == 0 || ra.len() < 6 + chcnt * 2 {
        return Ok(None);
    }

    // Skip optional FNAME (0x08), FCOMMENT (0x10), FHCRC (0x02) to locate start of deflate stream.
    let skip_cstring = |f: &mut File| -> Result<(), CoreError> {
        let mut b = [0u8; 1];
        for _ in 0..4096 {
            let n = f.read(&mut b)?;
            if n == 0 || b[0] == 0 {
                return Ok(());
            }
        }
        Err(CoreError::Render("dictzip 头部字段异常。".to_string()))
    };
    if (flg & 0x08) != 0 {
        skip_cstring(&mut file)?;
    }
    if (flg & 0x10) != 0 {
        skip_cstring(&mut file)?;
    }
    if (flg & 0x02) != 0 {
        let mut crc = [0u8; 2];
        file.read_exact(&mut crc)?;
    }
    let data_start = file.stream_position()?;

    let mut chunk_offsets = Vec::with_capacity(chcnt + 1);
    let mut running = 0u64;
    chunk_offsets.push(0);
    for c in 0..chcnt {
        let base = 6 + c * 2;
        let comp_len = u16::from_le_bytes([ra[base], ra[base + 1]]) as u64;
        running = running.saturating_add(comp_len);
        chunk_offsets.push(running);
    }

    Ok(Some(DictZipMeta {
        data_start,
        chunk_len: chlen,
        chunk_offsets,
    }))
}

fn read_stardict_entry_bytes(
    payload: &DictPayload,
    offset: u64,
    size: u32,
) -> Result<Vec<u8>, CoreError> {
    let want_len = (size as usize).min(MAX_ENTRY_BYTES);
    if want_len == 0 {
        return Ok(Vec::new());
    }
    match payload {
        DictPayload::PlainFile(path) => {
            let mut file = File::open(path)?;
            file.seek(SeekFrom::Start(offset))?;
            let mut buf = vec![0u8; want_len];
            let n = file.read(&mut buf)?;
            buf.truncate(n);
            Ok(buf)
        }
        DictPayload::PlainGzipFallback { data } => {
            let start = usize::try_from(offset).unwrap_or(data.len()).min(data.len());
            let end = start.saturating_add(want_len).min(data.len());
            Ok(data[start..end].to_vec())
        }
        DictPayload::DictZip { path, meta } => {
            let chlen = meta.chunk_len;
            let chcnt = meta.chunk_offsets.len().saturating_sub(1);
            let first_chunk = (offset / chlen) as usize;
            let last_byte = offset.saturating_add((want_len as u64).saturating_sub(1));
            let last_chunk = (last_byte / chlen) as usize;
            if first_chunk >= chcnt || last_chunk.saturating_sub(first_chunk) > 8 {
                return Err(CoreError::Render("词条偏移超出 dictzip 块范围。".to_string()));
            }
            let clamped_last = last_chunk.min(chcnt - 1);
            let comp_start = meta.data_start.saturating_add(meta.chunk_offsets[first_chunk]);
            let comp_end = meta.data_start.saturating_add(meta.chunk_offsets[clamped_last + 1]);
            let comp_len = comp_end.saturating_sub(comp_start) as usize;
            if comp_len == 0 || comp_len > 2 * 1024 * 1024 {
                return Err(CoreError::Render("dictzip 数据块大小异常。".to_string()));
            }
            let mut file = File::open(path)?;
            file.seek(SeekFrom::Start(comp_start))?;
            let mut comp_buf = vec![0u8; comp_len];
            file.read_exact(&mut comp_buf)?;

            let mut decoder = DeflateDecoder::new(&comp_buf[..])
                .take((chlen.saturating_mul((clamped_last - first_chunk + 1) as u64)).min(512 * 1024));
            let mut inflated = Vec::new();
            decoder.read_to_end(&mut inflated)?;

            let local_start = (offset - (first_chunk as u64) * chlen) as usize;
            if local_start >= inflated.len() {
                return Ok(Vec::new());
            }
            let local_end = local_start.saturating_add(want_len).min(inflated.len());
            Ok(inflated[local_start..local_end].to_vec())
        }
    }
}

fn decode_html_entities_plain(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            if semi <= 10 {
                let ent = &after[..semi];
                let decoded = match ent {
                    "amp" => Some("&".to_string()),
                    "lt" => Some("<".to_string()),
                    "gt" => Some(">".to_string()),
                    "quot" => Some("\"".to_string()),
                    "apos" | "#39" => Some("'".to_string()),
                    "nbsp" => Some(" ".to_string()),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string())
                    }
                    _ if ent.starts_with('#') => ent[1..]
                        .parse::<u32>()
                        .ok()
                        .and_then(char::from_u32)
                        .map(|c| c.to_string()),
                    _ => None,
                };
                if let Some(rep) = decoded {
                    out.push_str(&rep);
                    rest = &after[semi + 1..];
                    continue;
                }
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn strip_markup_to_plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in raw.chars() {
        if in_tag {
            if ch == '>' {
                in_tag = false;
                let tag_lower = tag_buf
                    .trim()
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(tag_lower.as_str(), "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "dtrn" | "ex")
                    && !out.ends_with('\n')
                {
                    out.push('\n');
                }
                tag_buf.clear();
            } else if tag_buf.len() < 48 {
                tag_buf.push(ch);
            }
        } else if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else {
            out.push(ch);
        }
    }
    let decoded = decode_html_entities_plain(&out);
    decoded
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_stardict_entry_data(
    raw: &[u8],
    same_type_sequence: Option<&str>,
) -> Option<(Option<String>, String)> {
    let mut phonetic: Option<String> = None;
    let mut parts: Vec<String> = Vec::new();
    let mut pos = 0usize;

    let handle_field = |kind: char,
                        slice: &[u8],
                        phonetic: &mut Option<String>,
                        parts: &mut Vec<String>| {
        if slice.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(slice);
        match kind {
            't' | 'y' => {
                let p = text.trim();
                if !p.is_empty() && phonetic.is_none() {
                    *phonetic = Some(p.to_string());
                }
            }
            'h' | 'g' | 'x' => {
                let clean = strip_markup_to_plain_text(&text);
                if !clean.is_empty() {
                    parts.push(clean);
                }
            }
            'm' => {
                let clean = text.trim();
                if !clean.is_empty() {
                    parts.push(clean.to_string());
                }
            }
            _ => {}
        }
    };

    if let Some(seq) = same_type_sequence {
        let chars: Vec<char> = seq.chars().collect();
        for (idx, &kind) in chars.iter().enumerate() {
            if pos >= raw.len() {
                break;
            }
            let is_last = idx + 1 == chars.len();
            if kind.is_ascii_lowercase() {
                if is_last {
                    handle_field(kind, &raw[pos..], &mut phonetic, &mut parts);
                    pos = raw.len();
                } else if let Some(rel_nul) = raw[pos..].iter().position(|&b| b == 0) {
                    handle_field(kind, &raw[pos..pos + rel_nul], &mut phonetic, &mut parts);
                    pos += rel_nul + 1;
                } else {
                    handle_field(kind, &raw[pos..], &mut phonetic, &mut parts);
                    pos = raw.len();
                }
            } else {
                if pos + 4 > raw.len() {
                    break;
                }
                let len =
                    u32::from_be_bytes([raw[pos], raw[pos + 1], raw[pos + 2], raw[pos + 3]])
                        as usize;
                pos += 4;
                let end = pos.saturating_add(len).min(raw.len());
                handle_field(kind.to_ascii_lowercase(), &raw[pos..end], &mut phonetic, &mut parts);
                pos = end;
            }
        }
    } else {
        while pos < raw.len() {
            let kind = raw[pos] as char;
            pos += 1;
            if kind.is_ascii_lowercase() {
                let end = raw[pos..]
                    .iter()
                    .position(|&b| b == 0)
                    .map_or(raw.len(), |r| pos + r);
                handle_field(kind, &raw[pos..end], &mut phonetic, &mut parts);
                pos = (end + 1).min(raw.len());
            } else if kind.is_ascii_uppercase() {
                if pos + 4 > raw.len() {
                    break;
                }
                let len =
                    u32::from_be_bytes([raw[pos], raw[pos + 1], raw[pos + 2], raw[pos + 3]])
                        as usize;
                pos += 4;
                let end = pos.saturating_add(len).min(raw.len());
                pos = end;
            } else {
                break;
            }
        }
    }

    let definition = parts.join("\n").trim().to_string();
    if definition.is_empty() {
        None
    } else {
        Some((phonetic, definition))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;
    use tempfile::TempDir;

    #[test]
    fn loads_tsv_glossary_with_inflection_and_suggestions() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("sample.tsv");
        fs::write(
            &path,
            "# comment\nrun\t/rʌn/\tv. 跑；运行\\nn. 跑步\nbook\t/bʊk/\tn. 书籍\nbookmark\tn. 书签\n",
        )
        .unwrap();

        let dict = load_local_dictionary(&path).unwrap();
        assert_eq!(dict.info().format, DictionaryFormat::Tsv);
        assert_eq!(dict.info().entry_count, 3);

        let exact = dict.lookup("“Run!”");
        assert_eq!(exact.entries.len(), 1);
        assert_eq!(exact.entries[0].phonetic.as_deref(), Some("/rʌn/"));
        assert!(exact.entries[0].definition.contains('\n'));

        let inflected = dict.lookup("running");
        assert_eq!(inflected.entries.len(), 1);
        assert_eq!(inflected.entries[0].word, "run");

        let books = dict.lookup("books");
        assert_eq!(books.entries.len(), 1);
        assert_eq!(books.entries[0].word, "book");

        let miss = dict.lookup("bo");
        assert!(miss.entries.is_empty());
        assert_eq!(miss.suggestions, vec!["book", "bookmark"]);
    }

    #[test]
    fn loads_json_object_and_array_glossaries() {
        let temp = TempDir::new().unwrap();
        let obj_path = temp.path().join("obj.json");
        fs::write(&obj_path, r#"{"Reed":"芦苇；留白阅读器","paper":"纸张"}"#).unwrap();
        let d1 = load_local_dictionary(&obj_path).unwrap();
        assert_eq!(d1.lookup("reed").entries[0].definition, "芦苇；留白阅读器");

        let arr_path = temp.path().join("arr.json");
        fs::write(
            &arr_path,
            r#"[{"word":"Serene","phonetic":"/səˈriːn/","definition":"宁静的"}]"#,
        )
        .unwrap();
        let d2 = load_local_dictionary(&arr_path).unwrap();
        let res = d2.lookup("serene");
        assert_eq!(res.entries[0].phonetic.as_deref(), Some("/səˈriːn/"));
        assert_eq!(res.entries[0].definition, "宁静的");
    }

    #[test]
    fn loads_stardict_plain_and_dictzip_and_strips_html() {
        let temp = TempDir::new().unwrap();
        let entry1 = b"/k\xc9\x91\xcb\x90m/\0<b>calm</b><br/>adj. \xe5\xae\x89\xe9\x9d\x99\xe7\x9a\x84 &amp; \xe5\x85\x8b\xe5\x88\xb6";
        let entry2 = b"/ri\xcb\x90d/\0<script>bad()</script><p>reed: \xe8\x8a\xa6\xe8\x8b\x87</p>";

        let mut plain_dict = Vec::new();
        let off1 = 0u32;
        plain_dict.extend_from_slice(entry1);
        let len1 = entry1.len() as u32;
        let off2 = plain_dict.len() as u32;
        plain_dict.extend_from_slice(entry2);
        let len2 = entry2.len() as u32;

        let mut idx = Vec::new();
        idx.extend_from_slice(b"calm\0");
        idx.extend_from_slice(&off1.to_be_bytes());
        idx.extend_from_slice(&len1.to_be_bytes());
        idx.extend_from_slice(b"reed\0");
        idx.extend_from_slice(&off2.to_be_bytes());
        idx.extend_from_slice(&len2.to_be_bytes());

        let ifo = format!(
            "StarDict's dict ifo file\nversion=2.4.2\nwordcount=2\nidxfilesize={}\nbookname=TestDict\nsametypesequence=th\n",
            idx.len()
        );
        let ifo_path = temp.path().join("test.ifo");
        fs::write(&ifo_path, &ifo).unwrap();
        fs::write(temp.path().join("test.idx"), &idx).unwrap();
        fs::write(temp.path().join("test.dict"), &plain_dict).unwrap();

        let d_plain = load_local_dictionary(&ifo_path).unwrap();
        assert_eq!(d_plain.info().name, "TestDict");
        let r1 = d_plain.lookup("calm");
        assert_eq!(r1.entries.len(), 1);
        assert!(r1.entries[0].definition.contains("安静的 & 克制"));
        assert!(!r1.entries[0].definition.contains("<b>"));
        let r2 = d_plain.lookup("reed");
        assert!(!r2.entries[0].definition.contains("<script>"));
        assert!(r2.entries[0].definition.contains("reed: 芦苇"));

        // Build a real RFC 1952 dictzip (.dict.dz) with RA chunk table
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&plain_dict).unwrap();
        let deflated = enc.finish().unwrap();
        let chunk_len = 1024u16;
        let mut ra = Vec::new();
        ra.extend_from_slice(&1u16.to_le_bytes()); // ver = 1
        ra.extend_from_slice(&chunk_len.to_le_bytes());
        ra.extend_from_slice(&1u16.to_le_bytes()); // chcnt = 1
        ra.extend_from_slice(&(deflated.len() as u16).to_le_bytes());
        let mut fextra = Vec::new();
        fextra.extend_from_slice(b"RA");
        fextra.extend_from_slice(&(ra.len() as u16).to_le_bytes());
        fextra.extend_from_slice(&ra);

        let mut dz = Vec::new();
        dz.extend_from_slice(&[0x1F, 0x8B, 0x08, 0x04, 0, 0, 0, 0, 0, 0]);
        dz.extend_from_slice(&(fextra.len() as u16).to_le_bytes());
        dz.extend_from_slice(&fextra);
        dz.extend_from_slice(&deflated);
        dz.extend_from_slice(&[0u8; 8]); // dummy trailer (unused by random-access chunk reader)

        fs::remove_file(temp.path().join("test.dict")).unwrap();
        fs::write(temp.path().join("test.dict.dz"), &dz).unwrap();
        let d_dz = load_local_dictionary(&ifo_path).unwrap();
        let rz = d_dz.lookup("calm");
        assert_eq!(rz.entries.len(), 1);
        assert!(rz.entries[0].definition.contains("安静的 & 克制"));
    }
}

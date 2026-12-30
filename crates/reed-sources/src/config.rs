use crate::{AddressPolicy, Result, SourceError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

const SOURCES: &str = "sources.json";
const SECRETS: &str = "source-credentials.json";
const FILE_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceKind {
    Opds,
    WebDav,
    Rss,
    Rule,
    Legado,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceConfig {
    pub id: String,
    pub name: String,
    pub kind: SourceKind,
    pub base_url: String,
    #[serde(default)]
    pub allow_lan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<Box<crate::rule_engine::Rule>>,
}

impl SourceConfig {
    pub fn policy(&self) -> Result<AddressPolicy> {
        match (self.allow_lan, self.kind) {
            (false, _) => Ok(AddressPolicy::PublicOnly),
            (true, SourceKind::Opds | SourceKind::WebDav) => Ok(AddressPolicy::AllowLan),
            _ => Err(SourceError::Blocked),
        }
    }

    pub fn validate(&self) -> Result<Url> {
        ensure_enabled(self)?;
        let endpoint = self.validate_metadata()?;
        if let Some(rule) = &self.rule {
            rule.validate_stored()?;
        }
        Ok(endpoint)
    }

    fn validate_metadata(&self) -> Result<Url> {
        if self.id.is_empty()
            || self.id.len() > 64
            || !self
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || self.name.trim().is_empty()
            || self.name.len() > 256
            || self.name.chars().any(char::is_control)
        {
            return Err(SourceError::InvalidConfig);
        }
        match (&self.rule, self.kind) {
            (Some(_), SourceKind::Rule | SourceKind::Legado) => {}
            (None, SourceKind::Opds | SourceKind::WebDav | SourceKind::Rss) => {}
            _ => return Err(SourceError::InvalidConfig),
        }
        self.endpoint()
    }

    pub(crate) fn endpoint(&self) -> Result<Url> {
        let url = endpoint(&self.base_url)?;
        self.policy()?.check_url(&url)?;
        Ok(url)
    }
}

fn endpoint(raw: &str) -> Result<Url> {
    if raw.len() > 4096
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(SourceError::InvalidConfig);
    }
    let url = Url::parse(raw).map_err(|_| SourceError::InvalidConfig)?;
    if url.query().is_some()
        || url.fragment().is_some()
        || url.as_str().len() > 4096
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.scheme(), "http" | "https")
    {
        return Err(SourceError::InvalidConfig);
    }
    Ok(url)
}

fn same_endpoint(a: &str, b: &str) -> bool {
    matches!((endpoint(a),endpoint(b)),(Ok(a),Ok(b)) if a==b)
}

// Kept out of SourceConfig, Debug, and every response returned to the WebView.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum SourceCredentials {
    Basic { username: String, password: String },
    Bearer { token: String },
    Cookie { cookie: String },
}

impl Drop for SourceCredentials {
    fn drop(&mut self) {
        match self {
            Self::Basic { username, password } => {
                username.zeroize();
                password.zeroize();
            }
            Self::Bearer { token } => token.zeroize(),
            Self::Cookie { cookie } => cookie.zeroize(),
        }
    }
}

impl SourceCredentials {
    pub(crate) fn validate(&self, url: &Url) -> Result<()> {
        let valid = |s: &str| !s.is_empty() && s.len() <= 8192 && !s.chars().any(char::is_control);
        let safe = match self {
            Self::Basic { username, password } => {
                valid(username) && !username.contains(':') && valid(password)
            }
            Self::Bearer { token } => valid(token) && token.bytes().all(|b| b.is_ascii_graphic()),
            Self::Cookie { cookie } => valid(cookie) && cookie.is_ascii(),
        };
        if !safe || url.scheme() != "https" {
            return Err(SourceError::Credentials);
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CredentialRecord {
    endpoint: String,
    kind: SourceKind,
    secret: SourceCredentials,
}
impl CredentialRecord {
    fn bound_to(&self, source: &SourceConfig) -> bool {
        self.kind == source.kind && same_endpoint(&self.endpoint, &source.base_url)
    }
}

type Secrets = BTreeMap<String, CredentialRecord>;

/// No command ever returns a credential. A save explicitly describes what to do
/// with the old record, including when switching endpoints or storage modes.
#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase", deny_unknown_fields)]
pub enum CredentialChange {
    Keep,
    Clear,
    Session { credentials: SourceCredentials },
    Remember { credentials: SourceCredentials },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    version: u8,
    sources: Vec<SourceConfig>,
    // Derived from the current parser policy, never trusted from disk.
    #[serde(skip)]
    unsupported_rules: BTreeSet<String>,
    // References refer to immutable, already synced ciphertext. The atomic rename
    // of this file commits configuration and credential selection together.
    protected: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pending: BTreeSet<String>,
    // Only explicit removals may retire an old record with no matching source.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    retired: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Legacy(Vec<SourceConfig>),
    Current(Catalog),
}

impl Catalog {
    fn validate(&self) -> Result<BTreeSet<String>> {
        let mut unsupported = BTreeSet::new();
        let mut seen = HashSet::new();
        for source in &self.sources {
            source.validate_metadata()?;
            // A rule accepted by a previous release can now be unsupported.
            // Keep it editable without authorizing its use or blocking other
            // sources. Endpoint and credential invariants still fail closed.
            if let Some(rule) = &source.rule {
                match rule.validate_stored() {
                    Err(SourceError::Rule) => {
                        unsupported.insert(source.id.clone());
                    }
                    other => other?,
                }
            }
            if !seen.insert(&source.id) {
                return Err(SourceError::InvalidConfig);
            }
        }
        if self.version != 2
            || self
                .pending
                .iter()
                .any(|id| !seen.contains(id) || self.protected.contains_key(id))
            || self
                .protected
                .iter()
                .any(|(id, name)| !seen.contains(id) || !valid_name(name))
        {
            return Err(SourceError::Storage);
        }
        Ok(unsupported)
    }
}

fn valid_name(name: &str) -> bool {
    name.strip_prefix("key-")
        .is_some_and(|s| s.len() == 24 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

const VAULT: &str = "source-vault";
const MAX_RECORD: usize = 128 * 1024;

fn read(path: &Path, limit: usize) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let capacity = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_file() && !is_reparse(&meta) && meta.len() <= limit as u64 => {
            meta.len() as usize + 1
        }
        _ => return Err(SourceError::Storage),
    };
    let mut buf = Zeroizing::new(Vec::with_capacity(capacity));
    fs::File::open(path)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut buf))
        .map_err(|_| SourceError::Storage)?;
    if buf.len() > limit {
        return Err(SourceError::Storage);
    }
    Ok(Some(buf))
}

fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(path)
        .and_then(|d| d.sync_all())
        .map_err(|_| SourceError::Storage)?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[derive(Default)]
struct RegistryState {
    sessions: Secrets,
    // Reuse only a fully validated configuration, never decrypted records.
    inspected: Option<([u8; 32], Arc<Catalog>)>,
}

/// One registry per application. Session-only secrets and the commit lock never
/// enter the persisted catalog or the reader backup.
pub struct SourceRegistry {
    directory: PathBuf,
    state: Mutex<RegistryState>,
    #[cfg(test)]
    fail_commit: std::sync::atomic::AtomicBool,
}

impl SourceRegistry {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            state: Mutex::default(),
            #[cfg(test)]
            fail_commit: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn vault_dir(&self) -> Result<PathBuf> {
        let dir = self.directory.join(VAULT);
        if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && !is_reparse(&m)) {
            return Err(SourceError::Storage);
        }
        Ok(dir)
    }

    fn protect(&self, id: &str, record: &CredentialRecord) -> Result<String> {
        let bytes =
            Zeroizing::new(serde_json::to_vec(&(id, record)).map_err(|_| SourceError::Vault)?);
        let protected = crate::vault::transform(&bytes, true)?;
        if protected.is_empty() || protected.len() > MAX_RECORD {
            return Err(SourceError::Vault);
        }
        fs::create_dir_all(self.directory.join(VAULT)).map_err(|_| SourceError::Storage)?;
        let dir = self.vault_dir()?;
        let mut file = tempfile::Builder::new()
            .prefix("key-")
            .rand_bytes(24)
            .tempfile_in(&dir)
            .map_err(|_| SourceError::Storage)?;
        let name = file
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(SourceError::Storage)?
            .to_owned();
        if !valid_name(&name) {
            return Err(SourceError::Storage);
        }
        file.write_all(&protected)
            .and_then(|_| file.as_file().sync_all())
            .map_err(|_| SourceError::Storage)?;
        sync_parent(&dir)?;
        file.keep().map_err(|_| SourceError::Storage)?;
        // A locked or unavailable key must not silently replace usable credentials.
        let verified = self.unprotect(id, &name).and_then(|saved| {
            if saved == *record {
                Ok(())
            } else {
                Err(SourceError::VaultInvalid)
            }
        });
        if let Err(e) = verified {
            let _ = fs::remove_file(dir.join(&name));
            return Err(e);
        }
        Ok(name)
    }

    fn unprotect(&self, id: &str, name: &str) -> Result<CredentialRecord> {
        let data =
            read(&self.vault_dir()?.join(name), MAX_RECORD)?.ok_or(SourceError::VaultInvalid)?;
        let raw = Zeroizing::new(crate::vault::transform(&data, false)?);
        let (bound, record): (String, CredentialRecord) =
            serde_json::from_slice(&raw).map_err(|_| SourceError::VaultInvalid)?;
        if bound != id {
            return Err(SourceError::VaultInvalid);
        }
        Ok(record)
    }

    fn collect(&self, catalog: &Catalog) {
        let Ok(dir) = self.vault_dir() else { return };
        let Ok(files) = fs::read_dir(dir) else { return };
        let live: HashSet<_> = catalog.protected.values().collect();
        for file in files.flatten() {
            let Ok(name) = file.file_name().into_string() else {
                continue;
            };
            if valid_name(&name)
                && !live.contains(&name)
                && file.file_type().is_ok_and(|t| t.is_file())
            {
                let _ = fs::remove_file(file.path());
            }
        }
    }

    fn commit(&self, catalog: &Catalog) -> Result<()> {
        if !catalog.validate()?.is_subset(&catalog.unsupported_rules) {
            return Err(SourceError::Rule);
        }
        let bytes = serde_json::to_vec(catalog).map_err(|_| SourceError::Storage)?;
        if bytes.len() > FILE_LIMIT {
            return Err(SourceError::TooLarge);
        }
        fs::create_dir_all(&self.directory).map_err(|_| SourceError::Storage)?;
        let mut temp =
            tempfile::NamedTempFile::new_in(&self.directory).map_err(|_| SourceError::Storage)?;
        temp.write_all(&bytes)
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|_| SourceError::Storage)?;
        #[cfg(test)]
        if self
            .fail_commit
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(SourceError::Storage);
        }
        temp.persist(self.directory.join(SOURCES))
            .map_err(|_| SourceError::Storage)?;
        // A successful rename is the commit point. Never discard the previous
        // sealed records until the catalog directory entry is durable.
        if sync_parent(&self.directory).is_ok() {
            self.collect(catalog);
        }
        Ok(())
    }

    // Configuration remains independently editable, including when reading the
    // old secrets file or using the platform keystore fails. Persist only IDs
    // still eligible for migration. Clear, removal and re-authorization revoke
    // that eligibility in the same atomic catalog commit.
    fn catalog(&self, state: &mut RegistryState) -> Result<Arc<Catalog>> {
        // Each queued cover still checks the actual file, even for edits
        // preserving size and timestamp, without recompiling every rule.
        let bytes = read(&self.directory.join(SOURCES), FILE_LIMIT)?;
        let fingerprint = bytes
            .as_ref()
            .map(|b| <[u8; 32]>::from(Sha256::digest(b.as_slice())));
        if let (Some(digest), Some((known, cached))) = (fingerprint, &state.inspected) {
            if *known == digest {
                return Ok(cached.clone());
            }
        }
        state.inspected = None;
        let stored = match bytes {
            Some(bytes) => serde_json::from_slice(&bytes).map_err(|_| SourceError::Storage)?,
            None => Stored::Legacy(Vec::new()),
        };
        let current = matches!(stored, Stored::Current(_));
        let mut catalog = match stored {
            Stored::Current(c) => c,
            Stored::Legacy(sources) => {
                let pending = match fs::symlink_metadata(self.directory.join(SECRETS)) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
                    _ => sources.iter().map(|s| s.id.clone()).collect(),
                };
                Catalog {
                    version: 2,
                    sources,
                    unsupported_rules: BTreeSet::new(),
                    protected: BTreeMap::new(),
                    pending,
                    retired: BTreeSet::new(),
                }
            }
        };
        if !catalog.retired.is_empty()
            && matches!(self.directory.join(SECRETS).try_exists(), Ok(false))
        {
            catalog.retired.clear();
        }
        catalog.unsupported_rules = catalog.validate()?;
        let catalog = Arc::new(catalog);
        if current && catalog.pending.is_empty() && catalog.retired.is_empty() {
            state.inspected = fingerprint.map(|digest| (digest, catalog.clone()));
        }
        Ok(catalog)
    }

    fn migrate(&self, catalog: &mut Catalog) -> Result<()> {
        let old = self.directory.join(SECRETS);
        let Some(raw) = read(&old, FILE_LIMIT).map_err(|_| SourceError::Migration)? else {
            return if catalog.pending.is_empty() {
                Ok(())
            } else {
                Err(SourceError::Migration)
            };
        };
        let secrets: Secrets = serde_json::from_slice(&raw).map_err(|_| SourceError::Migration)?;
        // Never discard an orphaned file or an unreadable catalog.
        if !self.directory.join(SOURCES).is_file() {
            return Err(SourceError::Migration);
        }
        let mut next = catalog.clone();
        let listed: HashSet<_> = catalog.sources.iter().map(|s| &s.id).collect();
        let unmatched = secrets
            .keys()
            .any(|id| !listed.contains(id) && !catalog.retired.contains(id));
        let mut issue = unmatched.then_some(SourceError::Migration);
        for source in &catalog.sources {
            let id = &source.id;
            if !catalog.pending.contains(id) {
                continue;
            }
            if let Some(record) = secrets.get(id) {
                let result = (|| {
                    if !record.bound_to(source) {
                        return Err(SourceError::Migration);
                    }
                    record.secret.validate(&source.endpoint()?)?;
                    self.protect(id, record)
                })();
                match result {
                    Ok(name) => {
                        next.protected.insert(id.clone(), name);
                    }
                    Err(e) => {
                        issue = Some(e);
                        continue;
                    }
                }
            }
            next.pending.remove(id);
        }
        if next.pending != catalog.pending {
            if let Err(e) = self.commit(&next) {
                // The previous references are still authoritative. Keep every
                // previously committed record, even for other pending sources.
                for (id, name) in &next.protected {
                    if !catalog.protected.contains_key(id) {
                        self.discard(name);
                    }
                }
                return Err(e);
            }
            *catalog = next;
        }
        if let Some(error) = issue {
            return Err(error);
        }
        // A v2 catalog without pending IDs is authoritative even if a crash
        // left the old file behind. Never reattach a cleared or replaced key.
        sync_parent(&self.directory)?;
        fs::remove_file(old).map_err(|_| SourceError::Migration)?;
        Ok(())
    }

    fn discard(&self, name: &str) {
        if let Ok(dir) = self.vault_dir() {
            let _ = fs::remove_file(dir.join(name));
        }
    }

    /// An explicit exit may leave the Android process alive. Forget session
    /// credentials without touching persisted selections or the key store.
    pub fn clear_session_credentials(&self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions
            .clear();
    }

    pub fn initialize(&self) -> Result<()> {
        let mut state = self.state.lock().map_err(|_| SourceError::Storage)?;
        let mut catalog = Arc::unwrap_or_clone(self.catalog(&mut state)?);
        self.migrate(&mut catalog)?;
        if self.directory.join(SOURCES).is_file() {
            self.collect(&catalog);
        }
        Ok(())
    }

    /// Only a safe, localizable status crosses IPC. Protected records are never listed.
    pub fn list_with_status(&self) -> Result<(Vec<SourceConfig>, Option<SourceError>)> {
        let mut state = self.state.lock().map_err(|_| SourceError::Storage)?;
        let mut catalog = Arc::unwrap_or_clone(self.catalog(&mut state)?);
        let status = self.migrate(&mut catalog).err().map(|e| match e {
            SourceError::VaultInvalid => SourceError::VaultInvalid,
            _ => SourceError::Migration,
        });
        let warning =
            status.or_else(|| (!catalog.unsupported_rules.is_empty()).then_some(SourceError::Rule));
        Ok((catalog.sources, warning))
    }

    pub fn list(&self) -> Result<Vec<SourceConfig>> {
        self.list_with_status().map(|(sources, _)| sources)
    }

    pub fn save_source(&self, config: SourceConfig) -> Result<()> {
        self.save_with_auth(config, CredentialChange::Keep)
    }

    pub fn save_with_auth(&self, mut config: SourceConfig, change: CredentialChange) -> Result<()> {
        let url = config.validate()?;
        config.base_url = url.to_string();
        let id = config.id.clone();
        let mut state = self.state.lock().map_err(|_| SourceError::Storage)?;
        let mut catalog = Arc::unwrap_or_clone(self.catalog(&mut state)?);
        let previous = catalog.sources.iter().position(|s| s.id == id);
        let same = previous.is_some_and(|i| {
            let old = &catalog.sources[i];
            same_endpoint(&old.base_url, &config.base_url) && old.kind == config.kind
        });
        let keep = matches!(change, CredentialChange::Keep);
        if keep
            && !same
            && (state.sessions.contains_key(&id)
                || catalog.pending.contains(&id)
                || catalog.protected.contains_key(&id))
        {
            return Err(SourceError::EndpointChanged);
        }
        let mut pending = None;
        if !keep {
            catalog.pending.remove(&id);
            catalog.protected.remove(&id);
            let remember = matches!(change, CredentialChange::Remember { .. });
            if let CredentialChange::Remember { credentials }
            | CredentialChange::Session { credentials } = change
            {
                credentials.validate(&url)?;
                let record = CredentialRecord {
                    endpoint: config.base_url.clone(),
                    kind: config.kind,
                    secret: credentials,
                };
                if remember {
                    catalog
                        .protected
                        .insert(id.clone(), self.protect(&id, &record)?);
                } else {
                    pending = Some(record);
                }
            }
        }
        if let Some(i) = previous {
            catalog.sources[i] = config;
        } else {
            catalog.sources.push(config);
        }
        if let Err(error) = self.commit(&catalog) {
            if !keep {
                if let Some(staged) = catalog.protected.get(&id) {
                    self.discard(staged);
                }
            }
            return Err(error);
        }
        if !keep {
            // Retry cleanup only after the replacement/clear has committed.
            let _ = self.migrate(&mut catalog);
            state.sessions.remove(&id);
            if let Some(record) = pending {
                state.sessions.insert(id, record);
            }
        }
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let mut state = self.state.lock().map_err(|_| SourceError::Storage)?;
        let mut catalog = Arc::unwrap_or_clone(self.catalog(&mut state)?);
        if catalog.sources.iter().any(|s| s.id == id)
            && !matches!(self.directory.join(SECRETS).try_exists(), Ok(false))
        {
            catalog.retired.insert(id.to_owned());
        }
        catalog.sources.retain(|s| s.id != id);
        catalog.protected.remove(id);
        catalog.pending.remove(id);
        self.commit(&catalog)?;
        let _ = self.migrate(&mut catalog);
        state.sessions.remove(id);
        Ok(())
    }

    pub(crate) fn snapshot(&self, id: &str) -> Result<(SourceConfig, Option<SourceCredentials>)> {
        let mut state = self.state.lock().map_err(|_| SourceError::Storage)?;
        let mut catalog = self.catalog(&mut state)?;
        if catalog.unsupported_rules.contains(id) {
            return Err(SourceError::Rule);
        }
        if catalog.pending.contains(id) {
            let status = self.migrate(Arc::make_mut(&mut catalog));
            if catalog.pending.contains(id) {
                return Err(status.err().unwrap_or(SourceError::Migration));
            }
        }
        let config = catalog
            .sources
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .ok_or(SourceError::NotFound)?;
        #[cfg(not(feature = "legado-js"))]
        ensure_enabled(&config)?;
        let record = if let Some(record) = state.sessions.get(id) {
            Some(record.clone())
        } else {
            catalog
                .protected
                .get(id)
                .map(|name| self.unprotect(id, name))
                .transpose()?
        };
        // Config and credentials were copied from one locked snapshot. Never
        // hold the registry lock while running the optional QuickJS compiler.
        drop(state);
        #[cfg(feature = "legado-js")]
        ensure_enabled(&config)?;
        if record.as_ref().is_some_and(|r| !r.bound_to(&config)) {
            return Err(SourceError::EndpointChanged);
        }
        let secret = record.map(|r| r.secret);
        if let Some(secret) = &secret {
            secret.validate(&config.endpoint()?)?;
        }
        Ok((config, secret))
    }
}

fn ensure_enabled(config: &SourceConfig) -> Result<()> {
    if let Some(rule) = &config.rule {
        crate::legado::check_enabled(&rule.transform)?;
    }
    Ok(())
}

fn is_reparse(_meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        _meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SourceConfig {
        SourceConfig {
            id: "local".into(),
            rule: None,
            name: "测试书源".into(),
            kind: SourceKind::Opds,
            base_url: "https://catalog.test/root/".into(),
            allow_lan: false,
        }
    }

    #[test]
    fn legacy_rule_restricted_by_new_policy_remains_editable_in_isolation() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let mut old = SourceConfig {
            id: "old".into(),
            kind: SourceKind::Rule,
            rule: Some(Box::new(crate::rule_engine::Rule {
                version: 1,
                search_url: "/search?q={{key}}".into(),
                books: "div:contains('book')".into(),
                title: "a@text".into(),
                url: "a@href".into(),
                chapters: "li".into(),
                chapter_title: "a@text".into(),
                chapter_url: "a@href".into(),
                content: "article".into(),
                ..Default::default()
            })),
            ..sample()
        };
        fs::write(
            dir.join(SOURCES),
            serde_json::to_vec(&[old.clone(), sample()]).unwrap(),
        )
        .unwrap();
        let registry = SourceRegistry::new(dir.clone());
        registry.initialize().unwrap();
        let (sources, status) = registry.list_with_status().unwrap();
        assert_eq!(sources.len(), 2);
        assert!(matches!(status, Some(SourceError::Rule)));
        assert!(matches!(registry.snapshot("old"), Err(SourceError::Rule)));
        assert!(registry.save_source(old.clone()).is_err());
        registry.save_source(sample()).unwrap();
        assert!(registry.snapshot("local").is_ok());
        old.rule.as_mut().unwrap().books = "div.book".into();
        registry.save_source(old).unwrap();
        let reopened = SourceRegistry::new(dir);
        assert!(reopened.list_with_status().unwrap().1.is_none());
        assert!(reopened.snapshot("old").is_ok());
        reopened.remove("old").unwrap();
        assert_eq!(reopened.list().unwrap().len(), 1);
    }

    #[test]
    fn invalid_addresses_and_illegal_opt_in_fail_closed() {
        for address in [
            "file:///book",
            "data:text/plain,book",
            "ftp://host/book",
            "http://localhost/",
            "http://127.1",
            "http://[::1]/",
            "http://169.254.169.254",
            "http://[::ffff:10.1.2.3]",
            "https://name:pass@server.test",
            "https://server.test?token=secret",
            "https://server.test/#secret",
        ] {
            assert!(
                SourceConfig {
                    base_url: address.into(),
                    ..sample()
                }
                .validate()
                .is_err(),
                "{address}"
            );
        }
        for kind in [SourceKind::Rss, SourceKind::Rule, SourceKind::Legado] {
            assert!(SourceConfig {
                kind,
                allow_lan: true,
                ..sample()
            }
            .validate()
            .is_err());
        }
        for kind in [SourceKind::Opds, SourceKind::WebDav] {
            let mut config = SourceConfig {
                kind,
                base_url: "http://192.168.10.4".into(),
                ..sample()
            };
            assert!(config.validate().is_err());
            config.allow_lan = true;
            assert!(config.validate().is_ok());
        }
    }

    fn token(value: &str) -> SourceCredentials {
        SourceCredentials::Bearer {
            token: value.to_string(),
        }
    }

    fn assert_token(registry: &SourceRegistry, expected: &str) {
        let secret = registry.snapshot("local").unwrap().1;
        assert!(
            matches!(secret, Some(SourceCredentials::Bearer { ref token }) if token == expected)
        );
    }

    #[test]
    fn session_changes_are_atomic_and_never_reappear_after_restart() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let registry = SourceRegistry::new(dir.clone());
        assert!(registry.list().unwrap().is_empty());
        assert!(!dir.join(SOURCES).exists());
        registry
            .save_with_auth(
                sample(),
                CredentialChange::Session {
                    credentials: token("session-private"),
                },
            )
            .unwrap();
        let edited = SourceConfig {
            name: "新名称".into(),
            ..sample()
        };
        registry
            .fail_commit
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            registry.save_with_auth(edited.clone(), CredentialChange::Clear),
            Err(SourceError::Storage)
        );
        assert_eq!(registry.list().unwrap()[0].name, sample().name);
        assert_token(&registry, "session-private");
        registry.save_source(edited.clone()).unwrap();
        assert_token(&registry, "session-private");
        let other = SourceRegistry::new(dir.clone());
        assert!(other.snapshot("local").unwrap().1.is_none());
        assert!(!dir.join(SECRETS).exists() && !dir.join(VAULT).exists());
        assert!(!fs::read_to_string(dir.join(SOURCES))
            .unwrap()
            .contains("session-private"));
        let http = SourceConfig {
            base_url: "http://books.test/".to_string(),
            ..sample()
        };
        assert_eq!(
            registry.save_with_auth(
                http,
                CredentialChange::Session {
                    credentials: token("secret")
                }
            ),
            Err(SourceError::Credentials)
        );
        assert_token(&registry, "session-private");
        let other = SourceConfig {
            base_url: "https://other.test".into(),
            ..sample()
        };
        assert_eq!(
            registry.save_source(other.clone()),
            Err(SourceError::EndpointChanged)
        );
        assert_token(&registry, "session-private");
        registry
            .save_with_auth(other, CredentialChange::Clear)
            .unwrap();
        assert!(registry.snapshot("local").unwrap().1.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn persistent_changes_are_encrypted_atomic_and_bound_to_source_and_address() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let registry = SourceRegistry::new(dir.clone());
        let remember = |v| CredentialChange::Remember {
            credentials: token(v),
        };
        registry
            .save_with_auth(sample(), remember("example-private"))
            .unwrap();
        assert!(!dir.join(SECRETS).exists());
        assert!(!dir.join("reader-state.json").exists());
        for path in [
            dir.join(SOURCES),
            fs::read_dir(dir.join(VAULT))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path(),
        ] {
            let bytes = fs::read(path).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("example-private"));
        }
        let reopened = SourceRegistry::new(dir.clone());
        assert_token(&reopened, "example-private");
        let edited = SourceConfig {
            name: "更名".into(),
            ..sample()
        };
        reopened
            .fail_commit
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            reopened.save_with_auth(edited.clone(), remember("replacement")),
            Err(SourceError::Storage)
        );
        assert_eq!(fs::read_dir(dir.join(VAULT)).unwrap().count(), 1);
        assert_token(&reopened, "example-private");
        assert_eq!(reopened.list().unwrap()[0].name, sample().name);
        reopened
            .save_with_auth(edited.clone(), remember("replacement"))
            .unwrap();
        assert_token(&reopened, "replacement");
        let other = SourceConfig {
            base_url: "https://other.test".into(),
            ..sample()
        };
        assert_eq!(
            reopened.save_source(other.clone()),
            Err(SourceError::EndpointChanged)
        );
        assert_token(&reopened, "replacement");
        reopened
            .save_with_auth(other, CredentialChange::Clear)
            .unwrap();
        assert!(reopened.snapshot("local").unwrap().1.is_none());
        assert_eq!(fs::read_dir(dir.join(VAULT)).unwrap().count(), 0);
        reopened
            .save_with_auth(sample(), remember("again"))
            .unwrap();
        reopened
            .save_with_auth(
                sample(),
                CredentialChange::Session {
                    credentials: token("once"),
                },
            )
            .unwrap();
        assert_token(&reopened, "once");
        assert!(SourceRegistry::new(dir.clone())
            .snapshot("local")
            .unwrap()
            .1
            .is_none());
        reopened.remove("local").unwrap();
        assert_eq!(fs::read_dir(dir.join(VAULT)).unwrap().count(), 0);
        assert!(reopened.list().unwrap().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_legacy_migration_retries_and_never_resurrects_stale_credentials() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let registry = SourceRegistry::new(dir.clone());
        let record = CredentialRecord {
            endpoint: sample().base_url,
            kind: sample().kind,
            secret: token("legacy"),
        };
        let legacy =
            serde_json::to_vec(&[("local", record)].into_iter().collect::<BTreeMap<_, _>>())
                .unwrap();
        fs::write(dir.join(SOURCES), serde_json::to_vec(&[sample()]).unwrap()).unwrap();
        fs::write(dir.join(SECRETS), &legacy).unwrap();
        registry
            .fail_commit
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(registry.initialize(), Err(SourceError::Storage));
        assert!(dir.join(SECRETS).exists());
        assert_eq!(fs::read_dir(dir.join(VAULT)).unwrap().count(), 0);
        registry.initialize().unwrap();
        assert_token(&registry, "legacy");
        assert!(!dir.join(SECRETS).exists());
        assert_eq!(fs::read_dir(dir.join(VAULT)).unwrap().count(), 1);
        registry
            .save_with_auth(sample(), CredentialChange::Clear)
            .unwrap();
        fs::write(dir.join(SECRETS), &legacy).unwrap();
        registry.initialize().unwrap();
        assert!(registry.snapshot("local").unwrap().1.is_none());
        assert!(!dir.join(SECRETS).exists());
    }

    #[test]
    fn unrelated_edits_keep_unmatched_legacy_data_but_explicit_removal_retires_it() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let registry = SourceRegistry::new(dir.clone());
        let record = CredentialRecord {
            endpoint: sample().base_url,
            kind: sample().kind,
            secret: token("synthetic"),
        };
        let legacy = serde_json::to_vec(&BTreeMap::from([("local", record)])).unwrap();
        fs::write(dir.join(SECRETS), &legacy).unwrap();
        assert_eq!(registry.initialize(), Err(SourceError::Migration));
        registry
            .save_source(SourceConfig {
                id: "other".into(),
                ..sample()
            })
            .unwrap();
        registry.remove("other").unwrap();
        registry.remove("local").unwrap(); // never registered, no permission to retire it
        assert_eq!(
            registry.list_with_status().unwrap().1,
            Some(SourceError::Migration)
        );
        assert_eq!(fs::read(dir.join(SECRETS)).unwrap(), legacy);

        fs::write(dir.join(SOURCES), serde_json::to_vec(&[sample()]).unwrap()).unwrap();
        registry.remove("local").unwrap();
        assert!(!dir.join(SECRETS).exists());
        registry.save_source(sample()).unwrap();
        assert!(registry.snapshot("local").unwrap().1.is_none());
    }

    #[test]
    fn malformed_files_are_not_overwritten_or_quoted_in_errors() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let registry = SourceRegistry::new(dir.clone());
        registry.save_source(sample()).unwrap();
        fs::write(dir.join(SECRETS), "secret-broken").unwrap();
        let (listed, status) = registry.list_with_status().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(status, Some(SourceError::Migration));
        registry.remove("local").unwrap();
        assert_eq!(
            fs::read_to_string(dir.join(SECRETS)).unwrap(),
            "secret-broken"
        );
        assert!(registry.list().unwrap().is_empty());
        assert!(!fs::read_to_string(dir.join(SOURCES))
            .unwrap()
            .contains("secret-broken"));
        fs::write(dir.join(SOURCES), "damaged").unwrap();
        assert_eq!(registry.save_source(sample()), Err(SourceError::Storage));
        assert_eq!(fs::read_to_string(dir.join(SOURCES)).unwrap(), "damaged");
    }

    #[test]
    fn cover_sessions_reuse_validated_catalog_but_detect_same_length_edits() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let registry = SourceRegistry::new(dir.clone());
        registry
            .save_with_auth(
                sample(),
                CredentialChange::Session {
                    credentials: token("session"),
                },
            )
            .unwrap();
        assert_token(&registry, "session");
        let cached = || {
            registry
                .state
                .lock()
                .unwrap()
                .inspected
                .as_ref()
                .unwrap()
                .1
                .clone()
        };
        let first = cached();
        assert_token(&registry, "session");
        assert!(Arc::ptr_eq(&first, &cached()));
        let path = dir.join(SOURCES);
        let raw = fs::read_to_string(&path).unwrap();
        fs::write(&path, raw.replace("/root/", "/side/")).unwrap();
        assert!(matches!(
            registry.snapshot("local"),
            Err(SourceError::EndpointChanged)
        ));
        assert!(!Arc::ptr_eq(&first, &cached()));
        fs::write(&path, "broken").unwrap();
        assert!(matches!(
            registry.snapshot("local"),
            Err(SourceError::Storage)
        ));
    }

    #[test]
    fn explicit_exit_forgets_transient_credentials_and_keeps_the_catalog_usable() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let registry = SourceRegistry::new(dir.clone());
        registry
            .save_with_auth(
                sample(),
                CredentialChange::Session {
                    credentials: token("temporary"),
                },
            )
            .unwrap();
        assert_token(&registry, "temporary");
        let original = fs::read(dir.join(SOURCES)).unwrap();
        registry.clear_session_credentials();
        assert!(registry.snapshot("local").unwrap().1.is_none());
        assert_eq!(fs::read(dir.join(SOURCES)).unwrap(), original);
        registry
            .save_with_auth(
                sample(),
                CredentialChange::Session {
                    credentials: token("next"),
                },
            )
            .unwrap();
        assert_token(&registry, "next");
    }

    #[test]
    fn endpoint_identity_preserves_path_and_rejects_ambiguous_addresses() {
        assert!(same_endpoint(
            "https://CATALOG.test:443/中文",
            "https://catalog.test/%E4%B8%AD%E6%96%87"
        ));
        assert!(same_endpoint(
            "https://[2001:db8::1]/",
            "https://[2001:0db8::1]"
        ));
        for new in [
            "https://catalog.test/root",
            "https://catalog.test/ROOT/",
            "https://catalog.test:441/root/",
            "https://catalog.test/root/?",
            "https://user@catalog.test/root/",
            "https://catalog.test/root/#",
            "http://catalog.test/root/",
            "https://catalog.test/root/\n",
        ] {
            assert!(!same_endpoint(&sample().base_url, new), "{new}");
        }
        for kind in [SourceKind::Rss, SourceKind::Opds] {
            assert!(SourceConfig {
                base_url: "https://catalog.test/?access_token=hidden".into(),
                kind,
                ..sample()
            }
            .validate()
            .is_err());
        }
    }

    #[test]
    fn damaged_legacy_credentials_do_not_disable_config_or_return_after_clear() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let registry = SourceRegistry::new(dir.clone());
        fs::write(dir.join(SOURCES), serde_json::to_vec(&[sample()]).unwrap()).unwrap();
        fs::write(dir.join(SECRETS), "broken legacy").unwrap();
        registry
            .save_source(SourceConfig {
                name: "更名".into(),
                ..sample()
            })
            .unwrap();
        let second = SourceConfig {
            id: "second".into(),
            ..sample()
        };
        registry.save_source(second.clone()).unwrap();
        assert_eq!(registry.list().unwrap().len(), 2);
        assert!(registry.snapshot("second").unwrap().1.is_none());
        assert!(matches!(
            registry.snapshot("local"),
            Err(SourceError::Migration)
        ));
        assert_eq!(
            registry.save_source(SourceConfig {
                kind: SourceKind::Rss,
                ..sample()
            }),
            Err(SourceError::EndpointChanged)
        );
        registry
            .save_with_auth(
                sample(),
                CredentialChange::Session {
                    credentials: token("once"),
                },
            )
            .unwrap();
        assert_token(&registry, "once");
        assert_eq!(
            fs::read_to_string(dir.join(SECRETS)).unwrap(),
            "broken legacy"
        );
        let old = CredentialRecord {
            endpoint: sample().base_url,
            kind: sample().kind,
            secret: token("never"),
        };
        fs::write(
            dir.join(SECRETS),
            serde_json::to_vec(&BTreeMap::from([("local", old)])).unwrap(),
        )
        .unwrap();
        let reopened = SourceRegistry::new(dir.clone());
        reopened.initialize().unwrap();
        assert!(reopened.snapshot("local").unwrap().1.is_none());
        assert!(!dir.join(SECRETS).exists());
    }

    #[cfg(windows)]
    #[test]
    fn partial_migration_binds_canonical_urls_and_retains_mismatched_secrets() {
        let temp = tempfile::tempdir().unwrap();
        let dir = reader_core::canonical_display_path(temp.path());
        let registry = SourceRegistry::new(dir.clone());
        let second = SourceConfig {
            id: "second".into(),
            ..sample()
        };
        fs::write(
            dir.join(SOURCES),
            serde_json::to_vec(&[sample(), second.clone()]).unwrap(),
        )
        .unwrap();
        let record = |url: &str| CredentialRecord {
            endpoint: url.into(),
            kind: sample().kind,
            secret: token("legacy"),
        };
        let legacy = BTreeMap::from([
            ("local", record("https://CATALOG.TEST:443/root/")),
            ("second", record("https://other.test/")),
        ]);
        fs::write(dir.join(SECRETS), serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(registry.initialize(), Err(SourceError::Migration));
        assert_token(&registry, "legacy");
        assert!(matches!(
            registry.snapshot("second"),
            Err(SourceError::Migration)
        ));
        registry
            .save_source(SourceConfig {
                base_url: "https://CATALOG.TEST:443/root/".into(),
                ..sample()
            })
            .unwrap();
        assert_token(&registry, "legacy");
        assert!(dir.join(SECRETS).exists());
        registry
            .save_with_auth(
                second,
                CredentialChange::Remember {
                    credentials: token("new"),
                },
            )
            .unwrap();
        assert!(!dir.join(SECRETS).exists());
        let reopened = SourceRegistry::new(dir);
        assert_token(&reopened, "legacy");
        assert!(reopened.snapshot("second").unwrap().1 == Some(token("new")));
    }

    #[test]
    fn credentials_require_tls_and_do_not_accept_control_characters() {
        let http = Url::parse("http://nas.test").unwrap();
        let https = Url::parse("https://nas.test").unwrap();
        assert!(SourceCredentials::Bearer {
            token: "private".into()
        }
        .validate(&http)
        .is_err());
        assert!(SourceCredentials::Cookie {
            cookie: "a\r\nb".into()
        }
        .validate(&https)
        .is_err());
        let mut raw = serde_json::to_value(sample()).unwrap();
        raw["token"] = "secret".into();
        assert!(serde_json::from_value::<SourceConfig>(raw).is_err());
    }
}

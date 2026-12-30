//! Narrow IPC surface. No generic URL fetch, credentials read-back or remote HTML response.
mod download;
pub(crate) mod serial;
use super::run_blocking;
use reed_sources::{crawler, legado, rule_engine};
use reed_sources::{
    opds::{Acquisition, Opds, SearchEndpoint},
    SourcePage, SourceProvider, SourceSession,
};
use reed_sources::{
    CancellationToken, CredentialChange, SourceClient, SourceConfig, SourceRegistry,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::State;

const MAX_JOBS: usize = 32;
const MAX_COVERS: usize = 6;

struct Active {
    token: CancellationToken,
    cover: bool,
}

#[derive(Default)]
struct Jobs {
    active: HashMap<String, Active>,
    history: crate::request_history::RequestHistory,
}

pub(crate) struct SourceState {
    directory: PathBuf,
    publish: download::Publications,
    downloads: Arc<tokio::sync::Semaphore>,
    building: Arc<tokio::sync::Mutex<()>>,
    offers: Mutex<HashMap<String, Offer>>,
    serial: AtomicU64,
    registry: Arc<SourceRegistry>,
    client: SourceClient,
    jobs: Mutex<Jobs>,
}

impl SourceState {
    pub(crate) fn new(directory: PathBuf) -> Self {
        Self {
            directory: directory.clone(),
            publish: download::Publications::default(),
            downloads: Arc::new(tokio::sync::Semaphore::new(2)),
            building: Arc::new(tokio::sync::Mutex::new(())),
            offers: Mutex::default(),
            serial: AtomicU64::new(1),
            registry: Arc::new(SourceRegistry::new(directory)),
            client: SourceClient::default(),
            jobs: Mutex::default(),
        }
    }

    pub(crate) fn initialize(&self) {
        let registry = self.registry.clone();
        tauri::async_runtime::spawn_blocking(move || {
            // Keep local reading independent of a locked vault. The next source
            // operation retries and surfaces a sanitized error to the user.
            let _ = registry.initialize();
        });
    }

    pub(super) fn cache_usage(&self) -> Result<serial::cache::Usage, String> {
        // The estimate is advisory. Actual eviction always rescans under the
        // writer lock. Never hold that lock while hashing books for settings.
        let busy = self.building.try_lock().is_err();
        let mut usage = serial::cache::usage(&self.directory, busy)?;
        if self.building.try_lock().is_err() {
            usage.mark_busy();
        }
        Ok(usage)
    }

    fn clear_cache(&self) -> Result<u64, String> {
        let _guard = self
            .building
            .try_lock()
            .map_err(|_| "正在下载连载，请完成或取消后再清理")?;
        serial::cache::clear(&self.directory)
    }

    fn start(&self, id: String) -> Result<Job<'_>, String> {
        self.register(id, false)
    }

    fn register(&self, id: String, cover: bool) -> Result<Job<'_>, String> {
        if id.trim().is_empty() || id.len() > 80 {
            return Err("无效的书源请求编号".into());
        }
        let mut jobs = self.jobs.lock().map_err(|_| "无法登记书源请求")?;
        if jobs.history.stale(Some(&id)) {
            return Err("操作已取消或请求已过期".into());
        }
        if jobs.active.len() >= MAX_JOBS
            || jobs.active.contains_key(&id)
            || (cover && jobs.active.values().filter(|j| j.cover).count() >= MAX_COVERS)
        {
            return Err("请求编号重复或已有过多进行中的请求".into());
        }
        let token = CancellationToken::new();
        jobs.active.insert(
            id.clone(),
            Active {
                token: token.clone(),
                cover,
            },
        );
        Ok(Job {
            id,
            token,
            state: self,
        })
    }

    fn cancel(&self, id: &str) -> bool {
        if id.trim().is_empty() || id.len() > 80 {
            return false;
        }
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = jobs.active.get(id) {
            job.token.cancel();
            return true;
        }
        jobs.history.cancel_unknown(id.to_owned());
        false
    }

    pub(crate) fn stop_requests(&self, exiting: bool) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        for job in jobs.active.values() {
            job.token.cancel();
        }
        // Android's explicit exit moves the task to the background. Drop
        // guards still own their IDs there and the queue must remain usable.
        if exiting {
            jobs.history.close();
            self.downloads.close();
            jobs.active.clear();
        }
        drop(jobs);
        self.offers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        if !exiting {
            // Explicit app exit runs on a worker. Don't wait for a registry
            // operation on the main thread during process shutdown.
            self.registry.clear_session_credentials();
        }
    }
}

struct Job<'a> {
    id: String,
    token: CancellationToken,
    state: &'a SourceState,
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        self.token.cancel();
        let mut jobs = self.state.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.active.remove(&self.id);
        jobs.history.finish(std::mem::take(&mut self.id));
    }
}

#[tauri::command]
pub(crate) async fn clear_serial_cache(app: tauri::AppHandle) -> Result<u64, String> {
    use tauri::Manager;
    run_blocking(move || app.state::<SourceState>().clear_cache()).await
}

#[derive(serde::Serialize)]
pub(crate) struct SourceListing {
    sources: Vec<SourceConfig>,
    warning: Option<String>,
}

#[tauri::command]
pub(crate) async fn list_sources(state: State<'_, SourceState>) -> Result<SourceListing, String> {
    let registry = state.registry.clone();
    run_blocking(move || {
        let (sources, status) = registry.list_with_status().map_err(describe)?;
        Ok(SourceListing {
            sources,
            warning: status.map(describe),
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_source(
    config: SourceConfig,
    auth: CredentialChange,
    state: State<'_, SourceState>,
) -> Result<(), String> {
    let registry = state.registry.clone();
    run_blocking(move || {
        registry
            .save_with_auth(config, auth)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn remove_source(id: String, state: State<'_, SourceState>) -> Result<(), String> {
    let registry = state.registry.clone();
    run_blocking(move || registry.remove(&id).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub(crate) async fn fetch_source_cover(
    id: String,
    href: String,
    request_id: String,
    state: State<'_, SourceState>,
) -> Result<String, String> {
    let job = state.register(request_id, true)?;
    let session = state.session(id, &job.token).await?;
    let cover = session
        .fetch_cover(&href, &job.token)
        .await
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "data:{};base64,{}",
        cover.mime_type(),
        reader_core::encode_base64_standard(cover.bytes())
    ))
}

#[tauri::command]
pub(crate) fn cancel_source_request(request_id: String, state: State<'_, SourceState>) -> bool {
    state.cancel(&request_id)
}

#[derive(Clone)]
struct Offer {
    source: Arc<SourceConfig>,
    book: Option<Arc<crawler::Book>>,
    title: String,
    link: Acquisition,
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct Progress {
    received: usize,
    total: Option<u64>,
}

fn describe(error: reed_sources::SourceError) -> String {
    match error {
        reed_sources::SourceError::Status(401 | 403) => {
            "书库拒绝访问，请检查账号或令牌及下载权限".into()
        }
        _ => error.to_string(),
    }
}

impl SourceState {
    async fn session(
        &self,
        id: String,
        cancel: &CancellationToken,
    ) -> Result<SourceSession, String> {
        let client = self.client.clone();
        let registry = self.registry.clone();
        reed_sources::run_source_work(cancel, move |_| client.session(&registry, &id))
            .await
            .map_err(describe)
    }
    fn authorize_page(
        &self,
        source: &SourceConfig,
        page: &mut SourcePage,
        token: &CancellationToken,
    ) -> Result<(), String> {
        // Keep only the current result page. Going back reloads the page and its authorizations.
        let mut offers = self.offers.lock().map_err(|_| "无法登记下载链接")?;
        if token.is_cancelled() {
            return Err("操作已取消".into());
        }
        offers.clear();
        let shared = Arc::new(source.clone());
        let book = page.serial.clone().map(Arc::new);
        for item in &mut page.items {
            for link in &mut item.downloads {
                link.ticket = self.serial.fetch_add(1, Ordering::Relaxed).to_string();
                offers.insert(
                    link.ticket.clone(),
                    Offer {
                        source: shared.clone(),
                        book: book.clone(),
                        title: item.title.clone(),
                        link: link.clone(),
                    },
                );
            }
        }
        Ok(())
    }
}

#[tauri::command]
pub(crate) async fn browse_source(
    id: String,
    href: Option<String>,
    search: Option<SearchEndpoint>,
    query: Option<String>,
    book: Option<String>,
    request_id: String,
    state: State<'_, SourceState>,
) -> Result<SourcePage, String> {
    let job = state.start(request_id)?;
    let session = state.session(id, &job.token).await?;
    let mut page = if session.source().rule.is_some() {
        match (book, href, query) {
            (Some(title), Some(url), _) if title.len() <= 1024 && url.len() <= 8192 => {
                crawler::catalog(&session, &url, &title, &job.token).await
            }
            (_, Some(url), Some(q)) if url.starts_with("page:") => {
                rule_engine::search(&session, &q, url[5..].parse().unwrap_or(0), &job.token).await
            }
            (_, Some(url), _) => rule_engine::next_page(&session, &url, &job.token).await,
            (_, _, Some(q)) => rule_engine::search(&session, &q, 1, &job.token).await,
            _ => Ok(SourcePage::with_title("输入关键词搜书")),
        }
    } else {
        match (search, query) {
            (None, None) => match session.source().kind {
                reed_sources::SourceKind::WebDav => {
                    reed_sources::webdav::WebDav
                        .browse(&session, href.as_deref(), &job.token)
                        .await
                }
                reed_sources::SourceKind::Rss => {
                    reed_sources::rss::Rss
                        .browse(&session, href.as_deref(), &job.token)
                        .await
                }
                _ => Opds.browse(&session, href.as_deref(), &job.token).await,
            },
            (Some(search), Some(query)) => {
                Opds::search(&session, &search, &query, &job.token).await
            }
            _ => return Err("搜索参数不完整".into()),
        }
    }
    .map_err(describe)?;
    if job.token.is_cancelled() {
        return Err("操作已取消".into());
    }
    state.authorize_page(session.source(), &mut page, &job.token)?;
    Ok(page)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportRequest {
    id: String,
    ticket: String,
    #[serde(default)]
    more: Vec<String>,
    replace: Option<String>,
    #[serde(default)]
    partial: bool,
    #[serde(default)]
    refresh: bool,
    request_id: String,
    session_epoch: u64,
    request_seq: u64,
}

#[tauri::command]
pub(crate) async fn download_source(
    request: ImportRequest,
    progress: tauri::ipc::Channel<Progress>,
    app: tauri::AppHandle,
    state: State<'_, SourceState>,
) -> Result<super::OpenTargetResponse, String> {
    use tauri::Manager;
    let job = state.start(request.request_id.clone())?;
    if request.more.len() >= reed_sources::epub_builder::MAX_CHAPTERS
        || request.ticket.len() > 32
        || request.more.iter().any(|id| id.len() > 32)
    {
        return Err("选章数量或下载编号无效".into());
    }
    let slot = tokio::select! {
        biased;
        _=job.token.cancelled()=>return Err("操作已取消".into()),
        permit=state.downloads.clone().acquire_owned()=>permit.map_err(|_|"操作已取消")?,
    };
    let mut offer = state
        .offers
        .lock()
        .map_err(|_| "无法读取下载信息")?
        .get(&request.ticket)
        .cloned()
        .ok_or("下载链接已过期，请刷新目录")?;
    let session = state.session(request.id.clone(), &job.token).await?;
    if offer.source.as_ref() != session.source() {
        return Err("书源已更改，请刷新目录".into());
    }
    let stamp = app
        .state::<super::AppState>()
        .register_request(Some(request.session_epoch), Some(request.request_seq));
    if app.state::<super::AppState>().is_request_stale(stamp) {
        return Err(super::STALE_REQUEST_ERR.into());
    }
    let root = state.directory.clone();
    if offer.book.is_some() {
        app.state::<super::AppState>().ensure_library_writable()?;
        let lock = state
            .building
            .clone()
            .try_lock_owned()
            .map_err(|_| "正在处理另一本连载")?;
        let mut items = vec![offer.clone()];
        {
            let offers = state.offers.lock().map_err(|_| "无法读取目录")?;
            let mut seen = std::collections::HashSet::from([request.ticket.as_str()]);
            for id in &request.more {
                let item = offers
                    .get(id)
                    .filter(|o| {
                        o.source == offer.source
                            && o.book
                                .as_ref()
                                .zip(offer.book.as_ref())
                                .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                    })
                    .ok_or("章节已过期")?;
                if !seen.insert(id.as_str()) {
                    return Err("重复的章节".into());
                }
                items.push(item.clone());
            }
        }
        let token = job.token.clone();
        return run_blocking(move || {
            // Keep writers excluded even if the invoking WebView closes.
            let _lock = lock;
            let _slot = slot;
            let prepared = serial::build(&root, &items, &session, &request, &token, &progress)?;
            let reader = app.state::<super::AppState>();
            let result = prepared.publish(&token, stamp, &reader)?;
            super::sync_watcher_from_state(&app, &reader, None);
            Ok(result)
        })
        .await;
    }
    if offer.link.article.is_none() && !request.more.is_empty() {
        return Err("不支持批量下载此文件".into());
    }
    let format = offer.link.format;
    let temp = run_blocking(move || download::stage(&root, format)).await?;
    let file = temp.reopen().map_err(|_| "无法创建书籍副本")?;
    if let Some(body) = offer.link.article.take() {
        let mut articles = vec![(
            offer.title.clone(),
            body,
            offer.link.chapter_key().to_owned(),
        )];
        if !request.more.is_empty() {
            let offers = state.offers.lock().map_err(|_| "无法读取文章")?;
            let mut seen = std::collections::HashSet::from([request.ticket]);
            for key in request.more {
                if !seen.insert(key.clone()) {
                    return Err("重复的文章".into());
                }
                let entry = offers
                    .get(&key)
                    .filter(|o| o.source == offer.source)
                    .ok_or("文章已过期")?;
                articles.push((
                    entry.title.clone(),
                    entry.link.article.clone().ok_or("文章内容缺失")?,
                    entry.link.chapter_key().to_owned(),
                ));
            }
            offer.title = format!("{} · {} 篇选集", offer.source.name, articles.len());
        }
        let title = offer.title.clone();
        reed_sources::run_source_work(&job.token, move |token| {
            use std::io::Write;
            let mut file = file;
            let data = reed_sources::rss::bundle_by_key(
                &title,
                articles
                    .iter()
                    .map(|(n, b, k)| (n.as_str(), b.as_str(), k.as_str())),
                token,
            )?;
            file.write_all(&data)
                .and_then(|_| file.sync_all())
                .map_err(|_| reed_sources::SourceError::Download)
        })
        .await
        .map_err(describe)?;
    } else {
        let mut last = std::time::Instant::now();
        Opds::download(
            &session,
            &offer.link,
            file,
            download::limit(format),
            &job.token,
            |received, total| {
                if received == 0
                    || last.elapsed().as_millis() >= 100
                    || Some(received as u64) == total
                {
                    let _ = progress.send(Progress { received, total });
                    last = std::time::Instant::now();
                }
            },
        )
        .await
        .map_err(describe)?;
    }
    let token = job.token.clone();
    run_blocking(move || {
        let sources = app.state::<SourceState>();
        let _slot = slot;
        let reader = app.state::<super::AppState>();
        let res = download::publish(
            temp,
            &offer.title,
            format,
            &token,
            stamp,
            &reader,
            &sources.publish,
        )?;
        super::sync_watcher_from_state(&app, &reader, None);
        Ok(res)
    })
    .await
}

#[tauri::command]
pub(crate) async fn list_serial_books(
    state: State<'_, SourceState>,
) -> Result<Vec<serial::Listed>, String> {
    let root = state.directory.clone();
    run_blocking(move || serial::list(&root)).await
}
#[tauri::command]
pub(crate) async fn preview_legado(
    input: String,
    request_id: String,
    state: State<'_, SourceState>,
) -> Result<Vec<legado::Preview>, String> {
    let job = state.start(request_id)?;
    reed_sources::run_source_work(&job.token, move |token| {
        legado::preview_with_cancel(&input, token)
    })
    .await
    .map_err(describe)
}
#[tauri::command]
pub(crate) async fn test_source_rule(
    rule: rule_engine::Rule,
    base: String,
    input: String,
    stage: String,
    request_id: String,
    state: State<'_, SourceState>,
) -> Result<Vec<String>, String> {
    let job = state.start(request_id)?;
    if input.len() > reed_sources::MAX_PAGE_BYTES {
        return Err("样本超过 2 MiB".into());
    }
    reed_sources::run_source_work(&job.token, move |token| {
        let cfg = SourceConfig {
            id: "test".into(),
            name: "test".into(),
            kind: reed_sources::SourceKind::Rule,
            base_url: base,
            rule: Some(Box::new(rule.clone())),
            allow_lan: false,
        };
        let url = cfg.validate()?;
        if stage == "content" {
            return Ok(vec![rule
                .content_page(&url, &input, token)?
                .0
                .chars()
                .take(600)
                .collect()]);
        }
        let items = rule
            .list_page(&url, &input, stage == "chapters", token)?
            .items;
        Ok(items
            .into_iter()
            .take(10)
            .map(|i| format!("{}  {}", i.title, i.href.unwrap_or_default()))
            .collect())
    })
    .await
    .map_err(describe)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_is_request_scoped_and_frees_slots_on_drop() {
        let temp = tempfile::tempdir().unwrap();
        let state = SourceState::new(reader_core::canonical_display_path(temp.path()));
        let first = state.start("one".into()).unwrap();
        let second = state.start("two".into()).unwrap();
        assert!(state.start("one".into()).is_err());
        assert!(state.cancel("one"));
        assert!(first.token.is_cancelled());
        assert!(!second.token.is_cancelled());
        drop(first);
        assert!(!state.cancel("one"));
        assert!(state.start("one".into()).is_err());
        assert!(!state.cancel("early"));
        for _ in 0..200 {
            assert!(!state.cancel("repeat"));
        }
        assert!(state.start("early".into()).is_err());
        assert!(!second.token.is_cancelled());
        state.stop_requests(false);
        assert!(second.token.is_cancelled());
        let resumed = state.start("resume".into()).unwrap();
        assert!(!resumed.token.is_cancelled());
        state.stop_requests(true);
        assert!(resumed.token.is_cancelled());
        assert!(state.start("new".into()).is_err());
        assert!(state.jobs.lock().unwrap().active.is_empty());
    }

    #[test]
    fn rejected_queued_or_panicking_jobs_do_not_steal_interactive_slots() {
        let temp = tempfile::tempdir().unwrap();
        let state = SourceState::new(temp.path().to_owned());
        let mut jobs = (0..MAX_COVERS)
            .map(|i| state.register(format!("cover-{i}"), true).unwrap())
            .collect::<Vec<_>>();
        assert!(state.register("overflow".into(), true).is_err());
        jobs.extend((MAX_COVERS..MAX_JOBS).map(|i| state.start(format!("search-{i}")).unwrap()));
        assert!(state.start("full".into()).is_err());
        drop(jobs);
        assert!(state.jobs.lock().unwrap().active.is_empty());
        let job = state.start("error".into()).unwrap();
        let token = job.token.clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _active = job;
            panic!("synthetic worker failure");
        }));
        assert!(token.is_cancelled());
        assert!(state.jobs.lock().unwrap().active.is_empty());
    }
}

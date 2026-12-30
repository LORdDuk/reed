use crate::parse::{self, PageBody};
use crate::{
    AddressPolicy, CancellationToken, Cover, Result, SourceConfig, SourceCredentials, SourceError,
    SourceRegistry, MAX_COVER_BYTES,
};
use reqwest::{dns, header, redirect, Client, RequestBuilder};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt},
    sync::Semaphore,
    time::Instant,
};
use url::{Host, Url};

pub const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(15);
const BOOK_DEADLINE: Duration = Duration::from_secs(30 * 60);
const BOOK_IDLE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Transfer {
    Page,
    Dav,
    Book,
}

impl Transfer {
    fn deadline(self) -> Duration {
        if self == Self::Book {
            BOOK_DEADLINE
        } else {
            DEADLINE
        }
    }
}

fn transport_error(error: reqwest::Error) -> SourceError {
    if error.is_timeout() {
        SourceError::Timeout
    } else {
        SourceError::Network
    }
}

// An IPv4 peer can be reported as a mapped address by a dual-stack socket.
// Only compare against DNS answers that have already passed the address policy.
fn matches_peer(peer: SocketAddr, answers: &[SocketAddr]) -> bool {
    answers
        .iter()
        .any(|a| a.port() == peer.port() && a.ip().to_canonical() == peer.ip().to_canonical())
}

const MAX_REDIRECTS: usize = 5;
const GAP: Duration = Duration::from_millis(250);
const MAX_HOSTS: usize = 512;

struct DomainGate {
    permits: Semaphore,
    next: tokio::sync::Mutex<Instant>,
}

impl DomainGate {
    async fn enter(&self) -> Result<tokio::sync::SemaphorePermit<'_>> {
        let permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| SourceError::Network)?;
        let mut next = self.next.lock().await;
        if *next > Instant::now() {
            tokio::time::sleep_until(*next).await;
        }
        *next = Instant::now() + GAP;
        Ok(permit)
    }
}

// Install exactly one checked DNS answer set per hop. There is no fallback resolver.
struct PinnedDns {
    host: String,
    answers: Vec<SocketAddr>,
}

impl dns::Resolve for PinnedDns {
    fn resolve(&self, name: dns::Name) -> dns::Resolving {
        let answers = if name.as_str().eq_ignore_ascii_case(&self.host) {
            self.answers.clone()
        } else {
            Vec::new()
        };
        Box::pin(async move { Ok(Box::new(answers.into_iter()) as dns::Addrs) })
    }
}

#[derive(Clone, Default)]
pub struct SourceClient {
    domains: Arc<Mutex<HashMap<String, Arc<DomainGate>>>>,
    #[cfg(test)]
    fixture: Option<Arc<tests::Fixture>>,
}

impl SourceClient {
    pub fn session(&self, registry: &SourceRegistry, id: &str) -> Result<SourceSession> {
        let (source, auth) = registry.snapshot(id)?;
        Ok(SourceSession {
            client: self.clone(),
            base: source.endpoint()?,
            source,
            auth,
        })
    }

    fn gate(&self, hostname: &str) -> Result<Arc<DomainGate>> {
        let key = hostname.trim_end_matches('.');
        let mut gates = self.domains.lock().map_err(|_| SourceError::Network)?;
        if let Some(gate) = gates.get(key) {
            return Ok(gate.clone());
        }
        if gates.len() >= MAX_HOSTS {
            gates.retain(|_, g| {
                Arc::strong_count(g) > 1
                    || g.next.try_lock().is_ok_and(|next| *next > Instant::now())
            });
            if gates.len() >= MAX_HOSTS {
                return Err(SourceError::Network);
            }
        }
        let gate = Arc::new(DomainGate {
            permits: Semaphore::new(2),
            next: tokio::sync::Mutex::new(Instant::now()),
        });
        gates.insert(key.into(), gate.clone());
        Ok(gate)
    }

    async fn resolve(&self, url: &Url, policy: AddressPolicy) -> Result<Vec<SocketAddr>> {
        let port = url.port_or_known_default().ok_or(SourceError::Blocked)?;
        let answers = match url.host().ok_or(SourceError::Blocked)? {
            Host::Ipv4(ip) => vec![SocketAddr::new(ip.into(), port)],
            Host::Ipv6(ip) => vec![SocketAddr::new(ip.into(), port)],
            Host::Domain(host) => {
                #[cfg(test)]
                if let Some(fixture) = &self.fixture {
                    return fixture.resolve(host, port, policy);
                }
                tokio::net::lookup_host((host, port))
                    .await
                    .map_err(|_| SourceError::Resolve)?
                    .collect()
            }
        };
        policy.check_answers(&answers)?;
        Ok(answers)
    }
}

pub struct SourceSession {
    client: SourceClient,
    base: Url,
    source: SourceConfig,
    auth: Option<SourceCredentials>,
}

impl SourceSession {
    #[cfg(feature = "legado-js")]
    pub(crate) fn public_script_session(&self) -> Result<Self> {
        if !matches!(
            self.source.kind,
            crate::SourceKind::Rule | crate::SourceKind::Legado
        ) || self.source.allow_lan
        {
            return Err(SourceError::Blocked);
        }
        Ok(Self {
            client: self.client.clone(),
            base: self.base.clone(),
            source: self.source.clone(),
            auth: None,
        })
    }

    pub fn source(&self) -> &SourceConfig {
        &self.source
    }

    pub async fn fetch_page(&self, href: &str, cancel: &CancellationToken) -> Result<Vec<u8>> {
        Ok(self.page(href, cancel).await?.1.bytes)
    }

    pub async fn fetch_cover(&self, href: &str, cancel: &CancellationToken) -> Result<Cover> {
        let bytes = self.fetch(href, MAX_COVER_BYTES, cancel).await?.1.bytes;
        parse::bounded(cancel, move |_| Cover::from_bytes(bytes)).await
    }

    pub(crate) async fn page(
        &self,
        href: &str,
        cancel: &CancellationToken,
    ) -> Result<(Url, PageBody)> {
        self.fetch(href, MAX_PAGE_BYTES, cancel).await
    }

    async fn fetch(
        &self,
        href: &str,
        limit: usize,
        cancel: &CancellationToken,
    ) -> Result<(Url, PageBody)> {
        let mut bytes = Vec::new();
        let (url, charset) = self
            .transfer(href, limit, cancel, &mut bytes, |_, _| {}, Transfer::Page)
            .await?;
        Ok((url, PageBody { bytes, charset }))
    }

    pub(crate) async fn transfer(
        &self,
        href: &str,
        limit: usize,
        cancel: &CancellationToken,
        sink: &mut (impl AsyncWrite + Unpin),
        progress: impl FnMut(usize, Option<u64>),
        mode: Transfer,
    ) -> Result<(Url, Option<&'static encoding_rs::Encoding>)> {
        if href.len() > 8192 {
            return Err(SourceError::InvalidConfig);
        }
        // A single budget covers rate limiting, DNS, TLS, redirects and all body chunks.
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(SourceError::Cancelled),
            result = tokio::time::timeout(mode.deadline(), self.follow(href,limit,sink,progress,mode)) =>
                result.map_err(|_| SourceError::Timeout)?,
        }
    }

    async fn follow(
        &self,
        href: &str,
        limit: usize,
        sink: &mut (impl AsyncWrite + Unpin),
        mut progress: impl FnMut(usize, Option<u64>),
        mode: Transfer,
    ) -> Result<(Url, Option<&'static encoding_rs::Encoding>)> {
        let mut url = self.base.join(href).map_err(|_| SourceError::Blocked)?;
        let mut same_origin = true;
        for hop in 0..=MAX_REDIRECTS {
            if url.as_str().len() > 8192 {
                return Err(SourceError::Blocked);
            }
            same_origin &= url.origin() == self.base.origin();
            let policy = if same_origin {
                self.source.policy()?
            } else {
                AddressPolicy::PublicOnly
            };
            policy.check_url(&url)?;
            if self.source.kind == crate::SourceKind::WebDav
                && !crate::webdav::within(&self.base, &url)
            {
                return Err(SourceError::Blocked);
            }
            let host = url.host_str().ok_or(SourceError::Blocked)?;
            let gate = self.client.gate(host)?;
            let _permit = gate.enter().await?;
            let answers = self.client.resolve(&url, policy).await?;
            let tls = shared_tls()?;
            // Only the loopback test fixture has its own trust root. The real
            // transport always uses the built-in roots and checks the peer.
            #[cfg(test)]
            let tls = self
                .client
                .fixture
                .as_ref()
                .and_then(|f| f.tls.clone())
                .unwrap_or(tls);
            let client = pinned_client(host, &answers, mode, tls)?;
            let mut request = if mode == Transfer::Dav {
                client.request(reqwest::Method::from_bytes(b"PROPFIND").map_err(|_|SourceError::Network)?,url.clone())
                  .header("Depth","1").header("Content-Type","application/xml; charset=utf-8")
                  .body(r#"<D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:displayname/><D:getcontenttype/></D:prop></D:propfind>"#)
            } else {
                client.get(url.clone())
            };
            if let Some(auth) = self.auth.as_ref().filter(|_| same_origin) {
                request = authenticated(request, auth, &url)?;
            }
            let mut response = request.send().await.map_err(transport_error)?;
            if !response
                .remote_addr()
                .is_some_and(|peer| matches_peer(peer, &answers))
            {
                return Err(SourceError::Blocked);
            }
            let status = response.status();
            if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                if hop == MAX_REDIRECTS {
                    return Err(SourceError::Redirect);
                }
                let location = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
                    .filter(|s| {
                        !s.is_empty() && s.len() <= 8192 && !s.chars().any(char::is_control)
                    })
                    .ok_or(SourceError::Redirect)?;
                let next = url.join(location).map_err(|_| SourceError::Redirect)?;
                if url.scheme() == "https" && next.scheme() != "https" {
                    return Err(SourceError::Redirect);
                }
                url = next;
                continue;
            }
            if !status.is_success() {
                return Err(SourceError::Status(status.as_u16()));
            }
            if response
                .content_length()
                .is_some_and(|len| len > limit as u64)
            {
                return Err(SourceError::TooLarge);
            }
            let charset = response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse::charset);
            let total = response.content_length();
            if status.as_u16() == 206 {
                return Err(SourceError::Status(206));
            }
            let mut received = 0;
            progress(received, total);
            while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
                if chunk.len() > limit - received {
                    return Err(SourceError::TooLarge);
                }
                sink.write_all(&chunk)
                    .await
                    .map_err(|_| SourceError::Download)?;
                received += chunk.len();
                progress(received, total);
            }
            if total.is_some_and(|size| size != received as u64) {
                return Err(SourceError::Network);
            }
            sink.flush().await.map_err(|_| SourceError::Download)?;
            return Ok((url, charset));
        }
        Err(SourceError::Redirect)
    }
}

fn authenticated(
    request: RequestBuilder,
    auth: &SourceCredentials,
    url: &Url,
) -> Result<RequestBuilder> {
    auth.validate(url)?;
    Ok(match auth {
        SourceCredentials::Basic { username, password } => {
            request.basic_auth(username, Some(password))
        }
        SourceCredentials::Bearer { token } => request.bearer_auth(token),
        SourceCredentials::Cookie { cookie } => {
            let mut value =
                header::HeaderValue::from_str(cookie).map_err(|_| SourceError::Credentials)?;
            value.set_sensitive(true);
            request.header(header::COOKIE, value)
        }
    })
}

fn tls_config() -> Result<rustls::ClientConfig> {
    // Explicit roots and provider keep Android independent of a JVM trust-store adapter.
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Match the workspace TLS provider on MinGW and the Android NDK.
    #[expect(
        deprecated,
        reason = "rustls 0.23.49 marks the ring provider deprecated for lack of PQ support"
    )]
    let provider = rustls::crypto::ring::default_provider();
    Ok(
        rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .map_err(|_| SourceError::Network)?
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

// Share roots/provider, never a resolver, auth header or connection pool across hops.
static TLS: LazyLock<Result<rustls::ClientConfig>> = LazyLock::new(tls_config);

fn shared_tls() -> Result<rustls::ClientConfig> {
    TLS.as_ref().cloned().map_err(|_| SourceError::Network)
}

fn pinned_client(
    host: &str,
    answers: &[SocketAddr],
    mode: Transfer,
    tls: rustls::ClientConfig,
) -> Result<Client> {
    Client::builder()
        .tls_backend_preconfigured(tls)
        .dns_resolver(Arc::new(PinnedDns {
            host: host.into(),
            answers: answers.to_vec(),
        }))
        .no_proxy()
        .redirect(redirect::Policy::none())
        .referer(false)
        .retry(reqwest::retry::never())
        .no_gzip()
        .no_brotli()
        .no_zstd()
        .no_deflate()
        .connect_timeout(DEADLINE)
        .read_timeout(if mode == Transfer::Book {
            BOOK_IDLE
        } else {
            DEADLINE
        })
        .timeout(mode.deadline())
        .build()
        .map_err(|_| SourceError::Network)
}

#[cfg(test)]
mod tests;

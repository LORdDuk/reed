//! Exercise the production credential store, TLS transport and parsers together.
//! The server is loopback-only, with a unique test certificate for this run.
use super::*;
use crate::{opds::Opds, rss::Rss, webdav::WebDav, CredentialChange, SourceProvider};
use tokio_rustls::TlsAcceptor;

fn credentials(request: &str) -> Vec<(String, &str)> {
    request
        .lines()
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| {
            name.eq_ignore_ascii_case("authorization") || name.eq_ignore_ascii_case("cookie")
        })
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim()))
        .collect()
}

fn response(request: &str, port: u16, book: &[u8]) -> Vec<u8> {
    let lower = request.to_ascii_lowercase();
    let path = request.split_whitespace().nth(1).unwrap_or_default();
    let headers = credentials(request);
    let allowed = match path {
        "/catalog" | "/book.epub" | "/redirect" => {
            headers == [("authorization".into(), "Bearer rc-token")]
        }
        "/dav/" | "/dav/book.epub" => headers == [("authorization".into(), "Basic dGVzdDpyYw==")],
        "/feed" => headers == [("cookie".into(), "sid=rc-test")],
        "/other" | "/returned" => headers.is_empty(),
        _ => false,
    };
    if !allowed {
        return b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_vec();
    }
    let body: &[u8] = match path {
        "/catalog" => br#"{"metadata":{"title":"Shelf"},"publications":[{"metadata":{"title":"RC"},"links":[{"rel":"http://opds-spec.org/acquisition","type":"application/epub+zip","href":"/book.epub"}]}]}"#,
        "/book.epub" | "/dav/book.epub" => book,
        "/dav/" if request.starts_with("PROPFIND ") && lower.contains("depth: 1") =>
            br#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/book.epub</d:href><d:propstat><d:prop><d:resourcetype/></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#,
        "/feed" => b"<rss><channel><title>News</title><item><title>RC</title><description>Story</description></item></channel></rss>",
        "/redirect" => return redirect(&format!("https://other.test:{port}/other")),
        "/other" => return redirect(&format!("https://catalog.test:{port}/returned")),
        "/returned" => b"public",
        _ => panic!("unexpected method or path"),
    };
    [
        format!("{OK}Content-Length: {}\r\n\r\n", body.len()).as_bytes(),
        body,
    ]
    .concat()
}

async fn endpoint() -> (SourceClient, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local = listener.local_addr().unwrap();
    let cert = rcgen::generate_simple_self_signed(vec!["catalog.test".into(), "other.test".into()])
        .unwrap();
    let provider = shared_tls().unwrap().crypto_provider().clone();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.cert.der().clone()).unwrap();
    let server = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()).into(),
        )
        .unwrap();
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let acceptor = TlsAcceptor::from(Arc::new(server));
    let cancel = CancellationToken::new();
    let mut book = crate::epub_builder::EpubBuilder::new("rc", "RC", None).unwrap();
    book.add_chapter("Test", "Sample", &cancel).unwrap();
    let book = book.finish(None, &cancel).unwrap();
    tokio::spawn(async move {
        while let Ok((raw, _)) = listener.accept().await {
            let Ok(mut socket) = acceptor.accept(raw).await else {
                continue;
            };
            let mut buf = [0; 4096];
            let mut used = 0;
            while !buf[..used].windows(4).any(|w| w == b"\r\n\r\n") {
                let len = socket.read(&mut buf[used..]).await.unwrap();
                assert!(len > 0);
                used += len;
            }
            let data = response(&String::from_utf8_lossy(&buf[..used]), local.port(), &book);
            socket.write_all(&data).await.unwrap();
            let _ = socket.shutdown().await;
        }
    });
    let fixture = Arc::new(Fixture {
        local,
        tls: Some(tls),
        answers: Mutex::default(),
        hits: AtomicUsize::new(0),
        started: Notify::new(),
        send_rest: Notify::new(),
    });
    (
        SourceClient {
            fixture: Some(fixture),
            ..Default::default()
        },
        local.port(),
    )
}

#[tokio::test]
async fn authenticated_https_sources_download_and_drop_secrets_across_redirects() {
    let (client, port) = endpoint().await;
    let temp = tempfile::tempdir().unwrap();
    let root = reader_core::canonical_display_path(temp.path());
    let registry = SourceRegistry::new(root.clone());
    let cancel = CancellationToken::new();
    for (id, path, kind, credentials) in [
        (
            "catalog",
            "catalog",
            SourceKind::Opds,
            SourceCredentials::Bearer {
                token: "rc-token".into(),
            },
        ),
        (
            "files",
            "dav/",
            SourceKind::WebDav,
            SourceCredentials::Basic {
                username: "test".into(),
                password: "rc".into(),
            },
        ),
        (
            "feed",
            "feed",
            SourceKind::Rss,
            SourceCredentials::Cookie {
                cookie: "sid=rc-test".into(),
            },
        ),
    ] {
        let config = SourceConfig {
            id: id.into(),
            name: id.into(),
            kind,
            base_url: format!("https://catalog.test:{port}/{path}"),
            allow_lan: false,
            rule: None,
        };
        registry
            .save_with_auth(config.clone(), CredentialChange::Session { credentials })
            .unwrap();
        let session = client.session(&registry, id).unwrap();
        let page = match kind {
            SourceKind::Opds => {
                // Same local endpoint, but no certificate for this hostname.
                let mismatch = format!("https://wrong.test:{port}/other");
                assert!(matches!(
                    session.fetch_page(&mismatch, &cancel).await,
                    Err(SourceError::Network)
                ));
                assert_eq!(
                    session.fetch_page("/redirect", &cancel).await.unwrap(),
                    b"public"
                );
                Opds.browse(&session, None, &cancel).await.unwrap()
            }
            SourceKind::WebDav => WebDav.browse(&session, None, &cancel).await.unwrap(),
            SourceKind::Rss => Rss.browse(&session, None, &cancel).await.unwrap(),
            _ => unreachable!(),
        };
        assert_eq!(page.items.len(), 1);
        let download = &page.items[0].downloads[0];
        if kind == SourceKind::Rss {
            assert_eq!(download.article.as_deref(), Some("Story"));
        } else {
            let file = root.join(format!("{id}.epub"));
            Opds::download(
                &session,
                download,
                std::fs::File::create(&file).unwrap(),
                100_000,
                &cancel,
                |_, _| {},
            )
            .await
            .unwrap();
            assert_eq!(
                reader_core::parse_epub_file(&file, None, None)
                    .unwrap()
                    .title,
                "RC"
            );
        }
        registry
            .save_with_auth(config, CredentialChange::Clear)
            .unwrap();
        let cleared = client.session(&registry, id).unwrap();
        assert!(matches!(
            cleared.fetch_page("", &cancel).await,
            Err(SourceError::Status(401))
        ));
    }
}

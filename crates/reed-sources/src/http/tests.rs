mod https;

use super::*;
use crate::SourceKind;
use std::{
    collections::VecDeque,
    net::IpAddr,
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Notify,
};

// Feed synthetic DNS results through the production policy before routing to the local server.
// No public addresses are contacted, and the test transport does not exist in release builds.
pub(super) struct Fixture {
    local: SocketAddr,
    pub(super) tls: Option<rustls::ClientConfig>,
    answers: Mutex<VecDeque<Vec<IpAddr>>>,
    hits: AtomicUsize,
    started: Notify,
    send_rest: Notify,
}

impl Fixture {
    pub(super) fn resolve(
        &self,
        host: &str,
        port: u16,
        policy: AddressPolicy,
    ) -> Result<Vec<SocketAddr>> {
        assert!(host.ends_with(".test"));
        let ips = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| vec!["8.8.8.8".parse().unwrap()]);
        let addresses: Vec<_> = ips
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect();
        policy.check_answers(&addresses)?;
        Ok(vec![self.local])
    }

    fn answer(&self, ip: &str) {
        self.answers
            .lock()
            .unwrap()
            .push_back(vec![ip.parse().unwrap()]);
    }
}

const GIF: &[u8] =
    b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
const OK: &str = "HTTP/1.1 200 OK\r\nConnection: close\r\n";
fn redirect(location: &str) -> Vec<u8> {
    format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").into_bytes()
}

async fn server() -> (SourceSession, Arc<Fixture>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local = listener.local_addr().unwrap();
    let fixture = Arc::new(Fixture {
        local,
        tls: None,
        answers: Mutex::default(),
        hits: AtomicUsize::new(0),
        started: Notify::new(),
        send_rest: Notify::new(),
    });
    let base = Url::parse(&format!("http://catalog.test:{}/", local.port())).unwrap();
    let source = SourceConfig {
        id: "sample".into(),
        name: "sample".into(),
        kind: SourceKind::Opds,
        base_url: base.to_string(),
        allow_lan: false,
        rule: None,
    };
    let session = SourceSession {
        base,
        source,
        auth: None,
        client: SourceClient {
            fixture: Some(fixture.clone()),
            ..SourceClient::default()
        },
    };
    let events = fixture.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let events = events.clone();
            tokio::spawn(async move {
                let mut buf = [0; 4096];
                let mut n = 0;
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(len) = stream.read(&mut buf[n..]).await else {
                        return;
                    };
                    if len == 0 {
                        return;
                    }
                    n += len;
                }
                let request = String::from_utf8_lossy(&buf[..n]);
                let path = request.split_whitespace().nth(1).unwrap();
                if request.to_ascii_lowercase().contains("authorization:")
                    || request.to_ascii_lowercase().contains("cookie:")
                {
                    return;
                }
                events.hits.fetch_add(1, Ordering::SeqCst);
                let body = match path {
                    "/dav/" if request.starts_with("PROPFIND ") && request.to_ascii_lowercase().contains("depth: 1") => {
                        let mut xml=String::from("<d:multistatus xmlns:d='DAV:'>");
                        for (href,folder) in [("/dav/",true),("/dav/%E4%B8%AD%20%E6%96%87.epub",false),("/dav/sub",true),("/dav/../outside.txt",false),("/dav/%2e%2e/bad.pdf",false),("/dav/sub%2Ffile.md",false),("/dav/bad.exe",false),("https://other.test/dav/book.pdf",false)] {
                            let kind=if folder{"<d:collection/>"}else{""};
                            xml.push_str(&format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype>{kind}</d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"));
                        }
                        format!("{OK}\r\n{xml}</d:multistatus>").into_bytes()
                    }
                    "/rss"=>format!("{OK}\r\n<rss><channel><title>日报</title><item><title>甲</title><description><![CDATA[<p>text</p><script>unwanted()</script>]]></description></item><item><title>乙</title><description>second</description></item></channel></rss>").into_bytes(),
                    "/atom"=>format!("{OK}\r\n<feed xmlns='http://www.w3.org/2005/Atom'><title>Atom</title><entry><title>First</title><content>Body</content></entry></feed>").into_bytes(),
                    "/query?q=%E4%B9%A6&page=1"=>format!("{OK}\r\n<div class='book'><a href='/detail'>Title:sample</a></div>").into_bytes(),
                    "/detail"=>format!("{OK}\r\n<a class='chapter' href='/c1'>One</a><a class='next' href='/toc2'>next</a>").into_bytes(),
                    "/toc2"=>format!("{OK}\r\n<a class='chapter' href='/c2'>Two</a>").into_bytes(),
                    "/c1"=>format!("{OK}\r\n<article>First</article><a class='more' href='/rest'>next</a>").into_bytes(),
                    "/rest"=>format!("{OK}\r\n<article>half</article>").into_bytes(),
                    "/c2"=>format!("{OK}\r\n<article>Second</article>").into_bytes(),
                    "/catalog" => redirect("/books/"),
                    "/books/" => [OK.as_bytes(), b"\r\n",br#"
<feed xmlns="http://www.w3.org/2005/Atom"><title>Books</title>
<link rel="search" type="application/opensearchdescription+xml" href="search.xml"/>
<link rel="next" href="?page=2"/>
<entry><title>By author</title><link type="application/atom+xml;profile=opds-catalog" href="authors"/></entry>
<entry xml:base="vol/"><title>A &amp; B</title><author><name>Lin</name></author>
<link rel="http://opds-spec.org/image/thumbnail" href="/cover"/>
<link rel="http://opds-spec.org/acquisition/open-access" type="application/epub+zip" href="book"/>
<link rel="http://opds-spec.org/acquisition/buy" type="application/pdf" href="paid.pdf"/></entry></feed>"#].concat(),
                    "/books/search.xml"=>[OK.as_bytes(), b"\r\n",br#"<OpenSearchDescription><Url type="text/html" template="/invalid"/>
                    <Url type="application/atom+xml" template="find?q={searchTerms}&amp;start={startIndex}"/></OpenSearchDescription>"#].concat(),
                    "/books/find?q=A%26B%20%23&start=1"|"/v2"=>[OK.as_bytes(), b"\r\n",br#"{"metadata":{"title":"Shelf"},"links":[{"rel":"search","href":"find{?query,title}","templated":true},{"rel":"next","href":"?page=3"}],
                    "navigation":[{"title":"New","href":"new"}],"groups":[{"publications":[{"metadata":{"title":{"en":"Sample"},"author":[{"name":"Lee"},"Kim"]},"images":[{"href":"large.jpg","width":1024},{"href":"small.jpg","width":120}],"links":[{"rel":["http://opds-spec.org/acquisition"],"href":"book.pdf","type":"application/pdf"},{"rel":"http://opds-spec.org/acquisition/borrow","href":"/borrow.epub"}]}]}]}"#].concat(),
                    "/find?query=%E4%B9%A6%20%2B"=>[OK.as_bytes(), b"\r\n",br#"{"metadata":{"title":"Match"},"publications":[]}"#].concat(),
                    "/books/vol/book"|"/dav/%E4%B8%AD%20%E6%96%87.epub"=>{
                        let token=CancellationToken::new();
                        let mut book=crate::epub_builder::EpubBuilder::new("test","Sample",None).unwrap();
                        book.add_chapter("Part one","One",&token).unwrap();
                        [OK.as_bytes(), b"\r\n",book.finish(None,&token).unwrap().as_slice()].concat()
                    }
                    "/private" => redirect("http://192.168.1.22/"),
                    "/metadata" => redirect("http://169.254.169.254/"),
                    "/mapped" => redirect("http://[::ffff:10.0.0.1]/"),
                    "/scheme" => redirect("file:///book"),
                    "/loop" => redirect("/loop"),
                    "/next" => redirect("/ok"),
                    "/cross" => redirect(&format!("http://other.test:{}/ok", local.port())),
                    "/huge" => format!("{OK}Content-Length: 2097153\r\n\r\n").into_bytes(),
                    "/chunks" => {
                        let data = vec![0; MAX_PAGE_BYTES + 1];
                        [
                            format!("{OK}Transfer-Encoding: chunked\r\n\r\n{:X}\r\n", data.len())
                                .as_bytes(),
                            &data,
                            b"\r\n0\r\n\r\n",
                        ]
                        .concat()
                    }
                    "/cover" => [
                        format!("{OK}Content-Type: text/plain\r\n\r\n").as_bytes(),
                        GIF,
                    ]
                    .concat(),
                    "/big-cover" => format!("{OK}Content-Length: 524289\r\n\r\n").into_bytes(),
                    "/forged" => format!("{OK}Content-Type: image/png\r\n\r\n<svg/>").into_bytes(),
                    "/slow-book" => [OK.as_bytes(),b"\r\n",br#"{"publications":[{"metadata":{"title":"test"},"links":[{"rel":"http://opds-spec.org/acquisition","href":"slow","type":"application/pdf"}]}]}"#].concat(),
                    "/slow" => {
                        let _ = stream
                            .write_all(format!("{OK}Content-Length: 8\r\n\r\nx").as_bytes())
                            .await;
                        events.started.notify_one();
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        return;
                    }
                    "/parts" => {
                        let _ = stream.write_all(format!("{OK}Content-Length: 2\r\n\r\na").as_bytes()).await;
                        events.started.notify_one();
                        events.send_rest.notified().await;
                        b"b".to_vec()
                    }
                    "/feed-gbk" => [format!("{OK}Content-Type: application/xml; charset=\"gbk\"\r\n\r\n").as_bytes(),
                        b"<feed><title>\xd6\xd0\xce\xc4</title><link rel='next' href='?page=2'/></feed>"].concat(),
                    "/auth" => {
                        b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 6\r\n\r\nsecret".to_vec()
                    }
                    _ => format!("{OK}Content-Length: 2\r\n\r\nok").into_bytes(),
                };
                let _ = stream.write_all(&body).await;
            });
        }
    });
    (session, fixture)
}

#[tokio::test]
async fn public_policy_rejects_before_contact_and_allows_only_checked_answers() {
    let (mut session, f) = server().await;
    let cancel = CancellationToken::new();
    for href in [
        "ftp://catalog.test/",
        "http://[::1]/",
        "http://127.0.0.1/",
        "http://[::ffff:127.0.0.1]/",
        "http://169.254.169.254/",
        "http://10.0.0.1/",
    ] {
        assert_eq!(
            session.fetch_page(href, &cancel).await,
            Err(SourceError::Blocked)
        );
    }
    f.answer("192.168.10.2");
    assert_eq!(
        session.fetch_page("/ok", &cancel).await,
        Err(SourceError::Blocked)
    );
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
    session.source.allow_lan = true;
    f.answer("192.168.10.2");
    assert_eq!(session.fetch_page("/ok", &cancel).await.unwrap(), b"ok");
    f.answer("192.168.10.2");
    f.answer("192.168.10.3");
    assert_eq!(
        session.fetch_page("/cross", &cancel).await,
        Err(SourceError::Blocked)
    );
    assert_eq!(f.hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn redirects_recheck_scheme_address_and_repeated_host_dns() {
    let (session, f) = server().await;
    let cancel = CancellationToken::new();
    for href in ["/private", "/metadata", "/mapped", "/scheme"] {
        assert_eq!(
            session.fetch_page(href, &cancel).await,
            Err(SourceError::Blocked)
        );
    }
    f.answer("8.8.8.8");
    f.answer("10.2.3.4");
    assert_eq!(
        session.fetch_page("/next", &cancel).await,
        Err(SourceError::Blocked)
    );
    assert_eq!(f.hits.load(Ordering::SeqCst), 5);
    assert_eq!(session.fetch_page("/next", &cancel).await.unwrap(), b"ok");
}

#[tokio::test]
async fn at_most_five_redirects_with_domain_pacing() {
    let (session, f) = server().await;
    let started = Instant::now();
    assert_eq!(
        session.fetch_page("/loop", &CancellationToken::new()).await,
        Err(SourceError::Redirect)
    );
    assert_eq!(f.hits.load(Ordering::SeqCst), 6);
    assert!(started.elapsed() >= 5 * GAP);
}

#[tokio::test]
async fn bounds_declared_and_streamed_bodies_and_masks_http_errors() {
    let (session, _) = server().await;
    let cancel = CancellationToken::new();
    for path in ["/huge", "/chunks"] {
        assert_eq!(
            session.fetch_page(path, &cancel).await,
            Err(SourceError::TooLarge)
        );
    }
    assert_eq!(
        session.fetch_page("/auth", &cancel).await,
        Err(SourceError::Status(401))
    );
}

#[tokio::test]
async fn raster_magic_not_remote_content_type_determines_accepted_covers() {
    let (session, _) = server().await;
    let cancel = CancellationToken::new();
    assert!(matches!(
        session.fetch_cover("/forged", &cancel).await,
        Err(SourceError::InvalidCover)
    ));
    assert!(matches!(
        session.fetch_cover("/big-cover", &cancel).await,
        Err(SourceError::TooLarge)
    ));
    let art = session.fetch_cover("/cover", &cancel).await.unwrap();
    assert_eq!(art.mime_type(), "image/gif");
    assert_eq!(art.bytes(), GIF);
    assert!(Cover::from_bytes(b"\x89PNG\r\n\x1a\n".to_vec()).is_err());
}

#[tokio::test]
async fn cancellation_before_and_during_stream_releases_domain_permits() {
    let (session, f) = server().await;
    let token = CancellationToken::new();
    token.cancel();
    assert_eq!(
        session.fetch_page("/slow", &token).await,
        Err(SourceError::Cancelled)
    );
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
    let token = CancellationToken::new();
    let (result, ()) = tokio::join!(session.fetch_page("/slow", &token), async {
        tokio::time::timeout(Duration::from_secs(3), f.started.notified())
            .await
            .unwrap();
        token.cancel();
    });
    assert_eq!(result, Err(SourceError::Cancelled));
    assert_eq!(
        session
            .client
            .gate("catalog.test")
            .unwrap()
            .permits
            .available_permits(),
        2
    );
}

#[tokio::test(start_paused = true)]
async fn deadline_includes_waiting_for_an_existing_domain_slot() {
    let (session, f) = server().await;
    let gate = session.client.gate("catalog.test").unwrap();
    let _one = gate.enter().await.unwrap();
    let _two = gate.enter().await.unwrap();
    let start = Instant::now();
    assert_eq!(
        session.fetch_page("/ok", &CancellationToken::new()).await,
        Err(SourceError::Timeout)
    );
    assert!(start.elapsed() >= DEADLINE);
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn secrets_are_omitted_on_cross_origin_requests() {
    let (mut session, f) = server().await;
    session.auth = Some(SourceCredentials::Bearer {
        token: "not-for-other-hosts".into(),
    });
    let token = CancellationToken::new();
    // The HTTP fixture must never receive authenticated requests.
    assert_eq!(
        session.fetch_page("/ok", &token).await,
        Err(SourceError::Credentials)
    );
    let href = format!("http://other.test:{}/headers", f.local.port());
    assert_eq!(session.fetch_page(&href, &token).await.unwrap(), b"ok");
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn opds_atom_redirect_opensearch_and_real_epub_download() {
    use crate::{opds::Opds, SourceProvider};
    let (s, _) = server().await;
    let token = CancellationToken::new();
    let page = Opds.browse(&s, Some("/catalog"), &token).await.unwrap();
    assert!(page.next.unwrap().ends_with("/books/?page=2"));
    assert!(page.items[0]
        .href
        .as_ref()
        .unwrap()
        .ends_with("/books/authors"));
    let item = &page.items[1];
    assert_eq!(item.title, "A & B");
    assert_eq!(item.author, "Lin");
    assert!(item.cover_href.as_ref().unwrap().ends_with("/cover"));
    assert_eq!(item.downloads.len(), 1);
    let results = Opds::search(&s, page.search.as_ref().unwrap(), "A&B #", &token)
        .await
        .unwrap();
    assert_eq!(results.title, "Shelf");
    let tmp = tempfile::tempdir().unwrap();
    let path = reader_core::canonical_display_path(tmp.path()).join("book.epub");
    let mut last = 0;
    Opds::download(
        &s,
        &item.downloads[0],
        std::fs::File::create(&path).unwrap(),
        100000,
        &token,
        |n, _| last = n,
    )
    .await
    .unwrap();
    assert_eq!(last as u64, path.metadata().unwrap().len());
    assert_eq!(
        reader_core::parse_epub_file(&path, None, None)
            .unwrap()
            .title,
        "Sample"
    );
    let file = tempfile::tempfile().unwrap();
    assert_eq!(
        Opds::download(&s, &item.downloads[0], file, 12, &token, |_, _| {}).await,
        Err(SourceError::TooLarge)
    );
}

#[tokio::test]
async fn opds_two_groups_keyword_template_and_rejections() {
    use crate::{opds::Opds, SourceProvider};
    let (s, _) = server().await;
    let token = CancellationToken::new();
    let page = Opds.browse(&s, Some("/v2"), &token).await.unwrap();
    assert_eq!(page.items.len(), 2);
    let result = &page.items[1];
    assert_eq!(result.author, "Lee、Kim");
    assert_eq!(result.downloads.len(), 1);
    assert!(result.cover_href.as_ref().unwrap().ends_with("/small.jpg"));
    assert!(!serde_json::to_string(result).unwrap().contains("book.pdf"));
    let search = Opds::search(&s, page.search.as_ref().unwrap(), "书 +", &token)
        .await
        .unwrap();
    assert_eq!(search.title, "Match");
    assert!(matches!(
        Opds.browse(&s, Some("/auth"), &token).await,
        Err(SourceError::Status(401))
    ));
    assert!(matches!(
        Opds.browse(&s, Some("/ok"), &token).await,
        Err(SourceError::InvalidCatalog)
    ));
}

#[test]
fn opds_basic_and_bearer_are_sensitive_https_headers() {
    let url = Url::parse("https://catalog.test/").unwrap();
    let client = pinned_client("catalog.test", &[], Transfer::Page, shared_tls().unwrap()).unwrap();
    for (auth, scheme) in [
        (
            SourceCredentials::Basic {
                username: "reader".into(),
                password: "example".into(),
            },
            "Basic ",
        ),
        (
            SourceCredentials::Bearer {
                token: "example".into(),
            },
            "Bearer ",
        ),
    ] {
        let request = authenticated(client.get(url.clone()), &auth, &url)
            .unwrap()
            .build()
            .unwrap();
        let header = &request.headers()[header::AUTHORIZATION];
        assert!(header.is_sensitive());
        assert!(header.to_str().unwrap().starts_with(scheme));
    }
}

#[tokio::test]
async fn opds_download_cancels_midstream() {
    use crate::{opds::Opds, SourceProvider};
    let (s, f) = server().await;
    let token = CancellationToken::new();
    let page = Opds.browse(&s, Some("/slow-book"), &token).await.unwrap();
    let file = tempfile::tempfile().unwrap();
    let download = Opds::download(
        &s,
        &page.items[0].downloads[0],
        file,
        1000,
        &token,
        |_, _| {},
    );
    let cancel = async {
        f.started.notified().await;
        token.cancel();
    };
    let (result, ()) = tokio::join!(download, cancel);
    assert_eq!(result, Err(SourceError::Cancelled));
}

#[tokio::test]
async fn dav_depth_one_keeps_direct_unicode_children_and_downloads() {
    use crate::{opds::Opds, webdav::WebDav, SourceProvider};
    let (mut s, _) = server().await;
    s.source.kind = SourceKind::WebDav;
    s.base = s.base.join("/dav/").unwrap();
    let token = CancellationToken::new();
    let page = WebDav.browse(&s, None, &token).await.unwrap();
    assert_eq!(page.items.len(), 2);
    assert!(page.items[0].href.as_ref().unwrap().ends_with("/dav/sub/"));
    assert_eq!(page.items[1].title, "中 文");
    let file = tempfile::tempfile().unwrap();
    Opds::download(
        &s,
        &page.items[1].downloads[0],
        file.try_clone().unwrap(),
        100000,
        &token,
        |_, _| {},
    )
    .await
    .unwrap();
    assert!(file.metadata().unwrap().len() > 100);
    assert!(matches!(
        WebDav.browse(&s, Some("../"), &token).await,
        Err(SourceError::Blocked)
    ));
    s.base = s.base.join("/").unwrap();
    assert!(matches!(
        WebDav.browse(&s, Some("/auth"), &token).await,
        Err(SourceError::Status(401))
    ));
}

#[tokio::test]
async fn rss_atom_and_safe_anthology() {
    use crate::{
        rss::{bundle, Rss},
        SourceProvider,
    };
    let (mut s, _) = server().await;
    s.source.kind = SourceKind::Rss;
    let token = CancellationToken::new();
    let page = Rss.browse(&s, Some("/rss"), &token).await.unwrap();
    let articles: Vec<_> = page
        .items
        .iter()
        .map(|i| (i.title.clone(), i.downloads[0].article.clone().unwrap()))
        .collect();
    let temp = tempfile::tempdir().unwrap();
    let path = reader_core::canonical_display_path(temp.path()).join("test.epub");
    std::fs::write(&path, bundle(&page.title, &articles, &token).unwrap()).unwrap();
    let book = reader_core::parse_epub_file(&path, None, None).unwrap();
    assert_eq!(book.toc.len(), 2);
    assert!(!book.html.contains("unwanted"));
    let feed = Rss.browse(&s, Some("/atom"), &token).await.unwrap();
    assert_eq!(feed.items[0].downloads[0].article.as_deref(), Some("Body"));
}

#[tokio::test]
async fn static_legado_search_paged_toc_and_chapters_to_epub() {
    use crate::{crawler, epub_builder::EpubBuilder, legado, rule_engine};
    let (mut s, _) = server().await;
    let config = serde_json::json!({
        "bookSourceName":"test","bookSourceUrl":s.base.as_str(),"searchUrl":"/query?q={{key}}&page={{page}}",
        "ruleSearch":{"bookList":"class.book","name":"@css:a@text##Title:##","bookUrl":"tag.a@href"},
        "ruleToc":{"chapterList":"@css:.chapter","chapterName":"text","chapterUrl":"href","nextTocUrl":".next@href"},
        "ruleContent":{"content":"tag.article@html","nextContentUrl":".more@href"}
    });
    let mut script = config.clone();
    script["ruleContent"]["content"] = "article@html@js:result.trim()".into();
    let mut blocked = config.clone();
    blocked["loginUrl"] = "https://demo.test".into();
    let preview =
        legado::preview(&serde_json::json!([config, script, blocked, {}]).to_string()).unwrap();
    assert_eq!(
        preview.iter().map(|p| p.status).collect::<Vec<_>>(),
        ["supported", "needs_js", "unsupported", "unsupported"]
    );
    s.source = preview.into_iter().next().unwrap().config.unwrap();
    let token = CancellationToken::new();
    let page = rule_engine::search(&s, "书", 1, &token).await.unwrap();
    assert_eq!(page.items[0].title, "sample");
    let list = crawler::catalog(&s, page.items[0].href.as_ref().unwrap(), "sample", &token)
        .await
        .unwrap();
    assert_eq!(list.items.len(), 2);
    let mut builder = EpubBuilder::new("series", "sample", None).unwrap();
    for item in list.items {
        let body = crawler::chapter(&s, &item.downloads[0], &token)
            .await
            .unwrap();
        builder.add_chapter(&item.title, &body, &token).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = reader_core::canonical_display_path(dir.path()).join("novel.epub");
    std::fs::write(&path, builder.finish(None, &token).unwrap()).unwrap();
    let book = reader_core::parse_epub_file(&path, None, None).unwrap();
    assert!(book.html.contains("Firsthalf"));
    assert_eq!(book.toc.len(), 2);
}

#[tokio::test]
async fn whole_book_has_independent_idle_and_total_budgets() {
    use tokio::time::{advance, pause, resume};
    for (idle, timeout) in [(18, false), (31, true)] {
        let (s, f) = server().await;
        let mut out = Vec::new();
        let cancel = CancellationToken::new();
        let first = Notify::new();
        let download = s.transfer(
            "/parts",
            2,
            &cancel,
            &mut out,
            |n, _| {
                if n == 1 {
                    first.notify_one()
                }
            },
            Transfer::Book,
        );
        let clock = async {
            first.notified().await;
            pause();
            advance(Duration::from_secs(idle)).await;
            tokio::task::yield_now().await;
            resume();
            f.send_rest.notify_one();
        };
        let (result, ()) = tokio::join!(download, clock);
        if timeout {
            assert_eq!(result.unwrap_err(), SourceError::Timeout);
        } else {
            result.unwrap();
            assert_eq!(out, b"ab");
        }
    }
    pause();
    let (session, f) = server().await;
    let gate = session.client.gate("catalog.test").unwrap();
    let _one = gate.enter().await.unwrap();
    let _two = gate.enter().await.unwrap();
    let start = Instant::now();
    assert_eq!(
        session
            .transfer(
                "/ok",
                10,
                &CancellationToken::new(),
                &mut Vec::new(),
                |_, _| {},
                Transfer::Book
            )
            .await
            .unwrap_err(),
        SourceError::Timeout
    );
    assert!(start.elapsed() >= BOOK_DEADLINE);
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn declared_charset_and_feed_pagination() {
    use crate::SourceProvider;
    let (mut s, _) = server().await;
    s.source.kind = crate::SourceKind::Rss;
    let page = crate::rss::Rss
        .browse(&s, Some("/feed-gbk"), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(page.title, "中文");
    assert!(page.next.unwrap().ends_with("/feed-gbk?page=2"));
}

#[test]
fn independently_pinned_clients_reuse_the_same_tls_provider() {
    let first = shared_tls().unwrap();
    let next = shared_tls().unwrap();
    assert!(Arc::ptr_eq(first.crypto_provider(), next.crypto_provider()));
}

#[test]
fn peer_matching_keeps_port_and_address_checks_on_dual_stack() {
    let public = "8.8.8.8:443".parse().unwrap();
    assert!(matches_peer(
        "[::ffff:8.8.8.8]:443".parse().unwrap(),
        &[public]
    ));
    assert!(!matches_peer(
        "[::ffff:8.8.8.8]:1443".parse().unwrap(),
        &[public]
    ));
    assert!(!matches_peer(
        "[::ffff:127.0.0.1]:443".parse().unwrap(),
        &[public]
    ));
    let v6 = "[2606:4700:4700::1111]:443".parse().unwrap();
    assert!(matches_peer(v6, &[v6]));
    assert!(!matches_peer(v6, &[public]));
}

#[cfg(feature = "legado-js")]
#[tokio::test]
async fn script_get_is_lazy_single_public_and_credential_free() {
    use crate::legado::sandbox::transform;
    let (mut session, fixture) = server().await;
    session.source.kind = SourceKind::Legado;
    session.auth = Some(SourceCredentials::Bearer {
        token: "private".into(),
    });
    let token = CancellationToken::new();
    for expr in ["result // java.ajax('/ok')", "true?result:java.ajax('/ok')"] {
        assert_eq!(
            transform(&session, "safe".into(), expr, &token)
                .await
                .unwrap(),
            "safe"
        );
    }
    assert_eq!(fixture.hits.load(Ordering::SeqCst), 0);
    assert_eq!(
        transform(&session, "".into(), "java.ajax('/ok') // text", &token)
            .await
            .unwrap(),
        "ok"
    );
    assert_eq!(fixture.hits.load(Ordering::SeqCst), 1);
    let repeated = "(()=>{try{for(let i=0;i<2;i++) java.ajax('/ok')}catch(e){}return 'silent'})()";
    assert_eq!(
        transform(&session, "".into(), repeated, &token).await,
        Err(SourceError::Rule)
    );
    assert_eq!(fixture.hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        transform(
            &session,
            "".into(),
            "java.ajax('http://127.0.0.1/')",
            &token
        )
        .await,
        Err(SourceError::Blocked)
    );
    assert_eq!(fixture.hits.load(Ordering::SeqCst), 2);
}

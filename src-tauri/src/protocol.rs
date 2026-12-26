use reader_core::workspace::read_scoped_asset_in_scope;
use reader_core::{
    parse_http_range_header, read_scoped_book_asset, read_scoped_pdf_slice, CoreError,
    PdfRangeRequest, ScopedAsset, WorkspaceScope,
};
use tauri::http::{header, Method, Response, StatusCode};

/// Serve strictly scoped local image assets for the `mdasset` custom protocol.
#[cfg(test)]
pub fn handle_mdasset_request(
    scope: Option<WorkspaceScope>,
    method: &Method,
    uri_path: &str,
) -> Response<Vec<u8>> {
    handle_mdasset_request_checked(scope, method, uri_path, None)
}

/// Serve strictly scoped local image assets for `mdasset` with Origin validation.
pub fn handle_mdasset_request_checked(
    scope: Option<WorkspaceScope>,
    method: &Method,
    uri_path: &str,
    origin_header: Option<Result<&str, ()>>,
) -> Response<Vec<u8>> {
    let allow_origin = match origin_header {
        None => None,
        Some(Ok(origin)) if is_allowed_app_origin(origin) => Some(origin),
        Some(Ok(_)) | Some(Err(())) => {
            return plain_error_response(StatusCode::FORBIDDEN, "Origin Not Allowed");
        }
    };
    if method != Method::GET {
        return plain_error_response(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
    }

    let Some(scope) = scope else {
        return plain_error_response(StatusCode::FORBIDDEN, "No active workspace");
    };

    let rel_path = uri_path.trim_start_matches('/');
    build_asset_response_with_origin(read_scoped_asset_in_scope(&scope, rel_path), allow_origin)
}

/// Serve strictly scoped embedded images from within container books for `bookasset`.
#[cfg(test)]
pub fn handle_bookasset_request(
    scope: Option<WorkspaceScope>,
    method: &Method,
    uri_path: &str,
) -> Response<Vec<u8>> {
    handle_bookasset_request_checked(scope, method, uri_path, None)
}

/// Serve strictly scoped embedded container book images for `bookasset` with Origin validation.
pub fn handle_bookasset_request_checked(
    scope: Option<WorkspaceScope>,
    method: &Method,
    uri_path: &str,
    origin_header: Option<Result<&str, ()>>,
) -> Response<Vec<u8>> {
    let allow_origin = match origin_header {
        None => None,
        Some(Ok(origin)) if is_allowed_app_origin(origin) => Some(origin),
        Some(Ok(_)) | Some(Err(())) => {
            return plain_error_response(StatusCode::FORBIDDEN, "Origin Not Allowed");
        }
    };
    if method != Method::GET {
        return plain_error_response(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
    }

    let Some(scope) = scope else {
        return plain_error_response(StatusCode::FORBIDDEN, "No active workspace");
    };

    let rel_path = uri_path.trim_start_matches('/');
    build_asset_response_with_origin(read_scoped_book_asset(&scope, rel_path), allow_origin)
}

/// Serve strictly scoped PDF byte slices with HTTP `Range`, `HEAD`, and CORS support (`pdfdoc://`).
#[cfg(test)]
pub fn handle_pdfdoc_request(
    scope: Option<WorkspaceScope>,
    method: &Method,
    uri_path: &str,
    range_header: Option<&str>,
    origin_header: Option<&str>,
) -> Response<Vec<u8>> {
    handle_pdfdoc_request_checked(
        scope,
        method,
        uri_path,
        range_header.map(Ok),
        origin_header.map(Ok),
    )
}

/// Serve strictly scoped PDF byte slices, distinguishing missing vs non-ASCII `Range`/`Origin` headers.
pub fn handle_pdfdoc_request_checked(
    scope: Option<WorkspaceScope>,
    method: &Method,
    uri_path: &str,
    range_header: Option<Result<&str, ()>>,
    origin_header: Option<Result<&str, ()>>,
) -> Response<Vec<u8>> {
    let allow_origin = match origin_header {
        None => None,
        Some(Ok(origin)) if is_allowed_app_origin(origin) => Some(origin),
        Some(Ok(_)) | Some(Err(())) => {
            return pdf_error_response(StatusCode::FORBIDDEN, "Origin Not Allowed", None);
        }
    };

    if method == Method::OPTIONS {
        return with_pdf_cors(
            Response::builder().status(StatusCode::NO_CONTENT),
            allow_origin,
        )
        .body(Vec::new())
        .expect("static preflight response");
    }

    if method != Method::GET && method != Method::HEAD {
        return pdf_error_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method Not Allowed",
            allow_origin,
        );
    }

    let Some(scope) = scope else {
        return pdf_error_response(StatusCode::FORBIDDEN, "No active workspace", allow_origin);
    };

    let range_req = if method == Method::HEAD {
        PdfRangeRequest::Head
    } else if let Some(raw_range_res) = range_header {
        let Ok(raw_range) = raw_range_res else {
            return pdf_error_response(
                StatusCode::BAD_REQUEST,
                "Malformed Range header",
                allow_origin,
            );
        };
        match parse_http_range_header(raw_range) {
            Ok(parsed) => parsed,
            Err(_) => {
                return pdf_error_response(
                    StatusCode::BAD_REQUEST,
                    "Malformed Range header",
                    allow_origin,
                );
            }
        }
    } else {
        PdfRangeRequest::Full
    };

    let rel_path = uri_path.trim_start_matches('/');
    match read_scoped_pdf_slice(&scope, rel_path, range_req) {
        Ok(slice) => {
            let mut builder = if let Some((start, end)) = slice.range {
                Response::builder()
                    .status(StatusCode::PARTIAL_CONTENT)
                    .header(
                        header::CONTENT_RANGE,
                        format!("bytes {start}-{end}/{}", slice.total_size),
                    )
                    .header(header::CONTENT_LENGTH, slice.bytes.len().to_string())
            } else {
                let content_len = if method == Method::HEAD {
                    slice.total_size
                } else {
                    slice.bytes.len() as u64
                };
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_LENGTH, content_len.to_string())
            };

            builder = with_pdf_cors(builder, allow_origin)
                .header(header::CONTENT_TYPE, "application/pdf")
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                .header(header::CACHE_CONTROL, "no-store");

            builder.body(slice.bytes).unwrap_or_else(|_| {
                pdf_error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Response build error",
                    allow_origin,
                )
            })
        }
        Err(CoreError::InvalidRange { total_size }) => with_pdf_cors(
            Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{total_size}"))
                .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            allow_origin,
        )
        .body(b"Range Not Satisfiable".to_vec())
        .expect("static 416 response"),
        Err(CoreError::NotFound(_)) => {
            pdf_error_response(StatusCode::NOT_FOUND, "Not Found", allow_origin)
        }
        Err(CoreError::OutOfScope(_)) | Err(CoreError::InvalidPath(_)) => {
            pdf_error_response(StatusCode::FORBIDDEN, "Forbidden", allow_origin)
        }
        Err(CoreError::FileTooLarge { .. }) => {
            pdf_error_response(StatusCode::PAYLOAD_TOO_LARGE, "PDF Too Large", allow_origin)
        }
        Err(_) => pdf_error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Internal Server Error",
            allow_origin,
        ),
    }
}

fn is_allowed_app_origin(origin: &str) -> bool {
    if matches!(
        origin,
        "http://tauri.localhost" | "https://tauri.localhost" | "tauri://localhost"
    ) {
        return true;
    }
    #[cfg(debug_assertions)]
    if matches!(origin, "http://localhost:1420" | "http://127.0.0.1:1420") {
        return true;
    }
    false
}

fn with_pdf_cors(
    mut builder: tauri::http::response::Builder,
    allow_origin: Option<&str>,
) -> tauri::http::response::Builder {
    if let Some(origin) = allow_origin {
        builder = builder.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    builder
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Accept-Ranges, Content-Encoding, Content-Length, Content-Range",
        )
        .header(header::VARY, "Origin")
}

fn pdf_error_response(
    status: StatusCode,
    message: &'static str,
    allow_origin: Option<&str>,
) -> Response<Vec<u8>> {
    with_pdf_cors(
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        allow_origin,
    )
    .body(message.as_bytes().to_vec())
    .expect("static pdf error response")
}

fn build_asset_response_with_origin(
    result: Result<ScopedAsset, CoreError>,
    allow_origin: Option<&str>,
) -> Response<Vec<u8>> {
    match result {
        Ok(asset) => {
            let mut builder = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, asset.mime_type)
                .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                .header(header::CACHE_CONTROL, "no-store")
                .header(header::VARY, "Origin");

            if let Some(origin) = allow_origin {
                builder = builder.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            }

            if asset.mime_type == "image/svg+xml" {
                builder = builder.header(
                    header::CONTENT_SECURITY_POLICY,
                    "default-src 'none'; style-src 'unsafe-inline'; sandbox",
                );
            }

            builder.body(asset.bytes).unwrap_or_else(|_| {
                plain_error_response(StatusCode::INTERNAL_SERVER_ERROR, "Response build error")
            })
        }
        Err(CoreError::NotFound(_)) => plain_error_response(StatusCode::NOT_FOUND, "Not Found"),
        Err(CoreError::OutOfScope(_)) | Err(CoreError::InvalidPath(_)) => {
            plain_error_response(StatusCode::FORBIDDEN, "Forbidden")
        }
        Err(CoreError::FileTooLarge { .. }) => {
            plain_error_response(StatusCode::PAYLOAD_TOO_LARGE, "Asset Too Large")
        }
        Err(_) => plain_error_response(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error"),
    }
}

fn plain_error_response(status: StatusCode, message: &'static str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(message.as_bytes().to_vec())
        .expect("static error response")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use reader_core::canonical_display_path;
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn serves_in_scope_png_and_svg_with_security_headers() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("docs");
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(root.join("assets/pic.png"), b"\x89PNG\r\n").unwrap();
        fs::write(root.join("assets/diagram.svg"), b"<svg></svg>").unwrap();

        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&root),
        };

        let png_res = handle_mdasset_request(Some(scope.clone()), &Method::GET, "/assets/pic.png");
        assert_eq!(png_res.status(), StatusCode::OK);
        assert_eq!(
            png_res.headers().get(header::CONTENT_TYPE).unwrap(),
            "image/png"
        );
        assert_eq!(
            png_res
                .headers()
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .unwrap(),
            "nosniff"
        );

        let svg_res = handle_mdasset_request(Some(scope), &Method::GET, "/assets/diagram.svg");
        assert_eq!(svg_res.status(), StatusCode::OK);
        assert_eq!(
            svg_res.headers().get(header::CONTENT_TYPE).unwrap(),
            "image/svg+xml"
        );
        assert_eq!(
            svg_res
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .unwrap(),
            "default-src 'none'; style-src 'unsafe-inline'; sandbox"
        );
    }

    #[test]
    fn rejects_traversal_non_image_missing_and_non_get_requests() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.png"), b"\x89PNG").unwrap();
        fs::write(root.join("readme.md"), b"# Hello").unwrap();

        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&root),
        };

        assert_eq!(
            handle_mdasset_request(None, &Method::GET, "/a.png").status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            handle_mdasset_request(Some(scope.clone()), &Method::POST, "/a.png").status(),
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert_eq!(
            handle_mdasset_request(Some(scope.clone()), &Method::GET, "/../outside/secret.png")
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            handle_mdasset_request(Some(scope.clone()), &Method::GET, "/readme.md").status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            handle_mdasset_request(Some(scope), &Method::GET, "/missing.png").status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn bookasset_serves_embedded_epub_images_and_blocks_disallowed_requests() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let root = temp.path().join("books");
        fs::create_dir_all(&root).unwrap();
        let epub_path = root.join("sample.epub");

        {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zip.start_file("OEBPS/images/fig.svg", opts).unwrap();
            zip.write_all(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>")
                .unwrap();
            zip.start_file("OEBPS/ch1.xhtml", opts).unwrap();
            zip.write_all(b"<html><body>Hi</body></html>").unwrap();
            zip.finish().unwrap();
        }

        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&root),
        };
        let book_hex = "73616d706c652e65707562"; // "sample.epub"

        let svg_res = handle_bookasset_request(
            Some(scope.clone()),
            &Method::GET,
            &format!("/{book_hex}/OEBPS/images/fig.svg"),
        );
        assert_eq!(svg_res.status(), StatusCode::OK);
        assert_eq!(
            svg_res.headers().get(header::CONTENT_TYPE).unwrap(),
            "image/svg+xml"
        );
        assert_eq!(
            svg_res
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .unwrap(),
            "default-src 'none'; style-src 'unsafe-inline'; sandbox"
        );

        assert_eq!(
            handle_bookasset_request(
                None,
                &Method::GET,
                &format!("/{book_hex}/OEBPS/images/fig.svg")
            )
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            handle_bookasset_request(
                Some(scope.clone()),
                &Method::POST,
                &format!("/{book_hex}/OEBPS/images/fig.svg")
            )
            .status(),
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert_eq!(
            handle_bookasset_request(
                Some(scope.clone()),
                &Method::GET,
                &format!("/{book_hex}/OEBPS/ch1.xhtml")
            )
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            handle_bookasset_request(
                Some(scope),
                &Method::GET,
                &format!("/{book_hex}/OEBPS/missing.png")
            )
            .status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn pdfdoc_supports_cors_head_partial_range_416_and_scope_checks() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("library");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let bytes = b"%PDF-1.4\nhello-pdf-range-streaming\n%%EOF\n";
        fs::write(root.join("doc.pdf"), bytes).unwrap();
        fs::write(outside.join("secret.pdf"), bytes).unwrap();
        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&root),
        };
        let doc_hex = "646f632e706466"; // "doc.pdf"

        let opts = handle_pdfdoc_request(
            Some(scope.clone()),
            &Method::OPTIONS,
            &format!("/{doc_hex}"),
            None,
            Some("http://tauri.localhost"),
        );
        assert_eq!(opts.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            opts.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .unwrap(),
            "http://tauri.localhost"
        );

        let head = handle_pdfdoc_request(
            Some(scope.clone()),
            &Method::HEAD,
            &format!("/{doc_hex}"),
            None,
            Some("http://tauri.localhost"),
        );
        assert_eq!(head.status(), StatusCode::OK);
        assert_eq!(head.headers().get(header::ACCEPT_RANGES).unwrap(), "bytes");
        assert_eq!(
            head.headers().get(header::CONTENT_LENGTH).unwrap(),
            &bytes.len().to_string()
        );
        assert!(head.body().is_empty());

        let partial = handle_pdfdoc_request(
            Some(scope.clone()),
            &Method::GET,
            &format!("/{doc_hex}"),
            Some("bytes=0-7"),
            None,
        );
        assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(partial.body(), b"%PDF-1.4");
        assert_eq!(
            partial.headers().get(header::CONTENT_RANGE).unwrap(),
            &format!("bytes 0-7/{}", bytes.len())
        );

        let oob = handle_pdfdoc_request(
            Some(scope.clone()),
            &Method::GET,
            &format!("/{doc_hex}"),
            Some("bytes=99999-"),
            None,
        );
        assert_eq!(oob.status(), StatusCode::RANGE_NOT_SATISFIABLE);

        let bad_hex = "2e2e2f6f7574736964652f7365637265742e706466"; // "../outside/secret.pdf"
        assert_eq!(
            handle_pdfdoc_request(
                Some(scope.clone()),
                &Method::GET,
                &format!("/{bad_hex}"),
                None,
                None
            )
            .status(),
            StatusCode::FORBIDDEN
        );

        let unknown_origin = handle_pdfdoc_request(
            Some(scope.clone()),
            &Method::HEAD,
            &format!("/{doc_hex}"),
            None,
            Some("https://evil.example"),
        );
        assert_eq!(unknown_origin.status(), StatusCode::FORBIDDEN);
        assert!(!unknown_origin
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));

        let no_origin = handle_pdfdoc_request(
            Some(scope.clone()),
            &Method::HEAD,
            &format!("/{doc_hex}"),
            None,
            None,
        );
        assert_eq!(no_origin.status(), StatusCode::OK);
        assert!(!no_origin
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));

        let bad_range = handle_pdfdoc_request_checked(
            Some(scope.clone()),
            &Method::GET,
            &format!("/{doc_hex}"),
            Some(Err(())),
            None,
        );
        assert_eq!(bad_range.status(), StatusCode::BAD_REQUEST);

        let bad_origin = handle_pdfdoc_request_checked(
            Some(scope),
            &Method::GET,
            &format!("/{doc_hex}"),
            None,
            Some(Err(())),
        );
        assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn bookasset_serves_docx_media_images_and_blocks_xml_or_outside() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let docx_path = docs.join("sample.docx");
        let file = fs::File::create(&docx_path).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("word/document.xml", opts).unwrap();
        writer.write_all(b"<w:document/>").unwrap();
        writer.start_file("word/media/pic.png", opts).unwrap();
        writer.write_all(b"\x89PNG\r\n\x1a\nOK").unwrap();
        writer.finish().unwrap();

        let scope = WorkspaceScope::Folder {
            root: reader_core::canonical_display_path(&docs),
        };
        let hex: String = "sample.docx".bytes().map(|b| format!("{b:02x}")).collect();

        let ok = handle_bookasset_request(
            Some(scope.clone()),
            &Method::GET,
            &format!("/{hex}/word/media/pic.png"),
        );
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers().get(header::CONTENT_TYPE).unwrap(), "image/png");
        assert!(ok.body().starts_with(b"\x89PNG"));

        let blocked_xml = handle_bookasset_request(
            Some(scope),
            &Method::GET,
            &format!("/{hex}/word/document.xml"),
        );
        assert_eq!(blocked_xml.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn bookasset_serves_pptx_media_images_and_blocks_xml_or_svg() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("slides");
        fs::create_dir_all(&docs).unwrap();
        let pptx_path = docs.join("talk.pptx");
        let file = fs::File::create(&pptx_path).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("ppt/presentation.xml", opts).unwrap();
        writer.write_all(b"<p:presentation/>").unwrap();
        writer.start_file("ppt/media/chart.png", opts).unwrap();
        writer.write_all(b"\x89PNG\r\n\x1a\nPPTXOK").unwrap();
        writer.start_file("ppt/media/vec.svg", opts).unwrap();
        writer.write_all(b"<svg/>").unwrap();
        writer.finish().unwrap();

        let scope = WorkspaceScope::Folder {
            root: reader_core::canonical_display_path(&docs),
        };
        let hex: String = "talk.pptx".bytes().map(|b| format!("{b:02x}")).collect();

        let ok = handle_bookasset_request(
            Some(scope.clone()),
            &Method::GET,
            &format!("/{hex}/ppt/media/chart.png"),
        );
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers().get(header::CONTENT_TYPE).unwrap(), "image/png");
        assert!(ok.body().starts_with(b"\x89PNG"));

        let blocked_xml = handle_bookasset_request(
            Some(scope.clone()),
            &Method::GET,
            &format!("/{hex}/ppt/presentation.xml"),
        );
        assert_eq!(blocked_xml.status(), StatusCode::FORBIDDEN);

        let blocked_svg = handle_bookasset_request(
            Some(scope),
            &Method::GET,
            &format!("/{hex}/ppt/media/vec.svg"),
        );
        assert_eq!(blocked_svg.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn bookasset_serves_mobi_embedded_images_and_blocks_non_images() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("books");
        fs::create_dir_all(&docs).unwrap();
        let mobi_path = docs.join("book.mobi");

        let body = b"<html><body><p>Hi</p></body></html>";
        let png = b"\x89PNG\r\n\x1a\nMOBIOK";
        let not_img = b"<svg></svg>";
        let mut rec0 = vec![0u8; 248];
        rec0[0..2].copy_from_slice(&1u16.to_be_bytes());
        rec0[4..8].copy_from_slice(&(body.len() as u32).to_be_bytes());
        rec0[8..10].copy_from_slice(&1u16.to_be_bytes());
        rec0[16..20].copy_from_slice(b"MOBI");
        rec0[20..24].copy_from_slice(&232u32.to_be_bytes());
        rec0[28..32].copy_from_slice(&65001u32.to_be_bytes());
        rec0[36..40].copy_from_slice(&6u32.to_be_bytes());
        rec0[108..112].copy_from_slice(&2u32.to_be_bytes());
        rec0[192..196].copy_from_slice(&u32::MAX.to_be_bytes());

        let records: [&[u8]; 4] = [&rec0, body, png, not_img];
        let mut hdr = vec![0u8; 78];
        hdr[0..4].copy_from_slice(b"book");
        hdr[60..64].copy_from_slice(b"BOOK");
        hdr[64..68].copy_from_slice(b"MOBI");
        hdr[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());

        let mut off = (78 + records.len() * 8) as u32;
        let mut out = hdr;
        for (i, r) in records.iter().enumerate() {
            out.extend_from_slice(&off.to_be_bytes());
            out.extend_from_slice(&[0, 0, 0, i as u8]);
            off += r.len() as u32;
        }
        for r in records {
            out.extend_from_slice(r);
        }
        fs::write(&mobi_path, out).unwrap();

        let scope = WorkspaceScope::Folder {
            root: reader_core::canonical_display_path(&docs),
        };
        let hex: String = "book.mobi".bytes().map(|b| format!("{b:02x}")).collect();

        let ok = handle_bookasset_request(
            Some(scope.clone()),
            &Method::GET,
            &format!("/{hex}/res/1.png"),
        );
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers().get(header::CONTENT_TYPE).unwrap(), "image/png");
        assert!(ok.body().starts_with(b"\x89PNG"));

        let blocked_svg =
            handle_bookasset_request(Some(scope), &Method::GET, &format!("/{hex}/res/2.svg"));
        assert_eq!(blocked_svg.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn protocols_block_ignored_hidden_directories_in_folder_scope() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("repo");
        let hidden = root.join(".hidden");
        fs::create_dir_all(&hidden).unwrap();
        let png = b"\x89PNG\r\n\x1a\nHIDDEN";
        let pdf = b"%PDF-1.4\n1 0 obj<<>>endobj\n%%EOF";
        fs::write(hidden.join("secret.png"), png).unwrap();
        fs::write(hidden.join("secret.pdf"), pdf).unwrap();

        let scope = WorkspaceScope::Folder {
            root: reader_core::canonical_display_path(&root),
        };
        let img_res =
            handle_mdasset_request(Some(scope.clone()), &Method::GET, "/.hidden/secret.png");
        assert_eq!(img_res.status(), StatusCode::FORBIDDEN);

        let pdf_hex: String = ".hidden/secret.pdf"
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect();
        let pdf_res = handle_pdfdoc_request(
            Some(scope),
            &Method::GET,
            &format!("/{pdf_hex}"),
            None,
            None,
        );
        assert_eq!(pdf_res.status(), StatusCode::FORBIDDEN);

        // Explicitly opened SingleFile inside a hidden dir still allows reading that exact PDF.
        let single_scope = WorkspaceScope::from_single_file(&hidden.join("secret.pdf")).unwrap();
        let single_hex: String = "secret.pdf".bytes().map(|b| format!("{b:02x}")).collect();
        let ok_res = handle_pdfdoc_request(
            Some(single_scope),
            &Method::GET,
            &format!("/{single_hex}"),
            None,
            None,
        );
        assert_eq!(ok_res.status(), StatusCode::OK);
    }

    fn create_directory_link(link: &std::path::Path, target: &std::path::Path) -> bool {
        #[cfg(windows)]
        {
            let created = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|status| status.success())
                .unwrap_or(false);
            created && link.exists()
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok() && link.exists()
        }
    }

    #[test]
    fn mdasset_rejects_asset_root_replaced_by_ancestor_junction() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(docs.join("pic.png"), b"\x89PNG\r\n").unwrap();
        fs::write(outside.join("secret.png"), b"\x89PNG\r\n").unwrap();

        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&docs),
        };
        assert_eq!(
            handle_mdasset_request(Some(scope.clone()), &Method::GET, "/pic.png").status(),
            StatusCode::OK
        );

        // Simulate the root path being renamed and replaced by a junction/symlink to
        // an attacker-controlled directory that also contains image files.
        fs::rename(&docs, temp.path().join("docs-moved")).unwrap();
        if !create_directory_link(&docs, &outside) {
            return;
        }
        let swallowed = handle_mdasset_request(Some(scope), &Method::GET, "/secret.png");
        assert_eq!(swallowed.status(), StatusCode::FORBIDDEN);

        #[cfg(windows)]
        let _ = fs::remove_dir(&docs);
        #[cfg(unix)]
        let _ = fs::remove_file(&docs);
    }

    #[test]
    fn mdasset_and_bookasset_reject_disallowed_origins() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        fs::write(docs.join("pic.png"), b"\x89PNG\r\n").unwrap();
        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&docs),
        };

        let bad_md = handle_mdasset_request_checked(
            Some(scope.clone()),
            &Method::GET,
            "/pic.png",
            Some(Ok("https://evil.example")),
        );
        assert_eq!(bad_md.status(), StatusCode::FORBIDDEN);

        let good_md = handle_mdasset_request_checked(
            Some(scope.clone()),
            &Method::GET,
            "/pic.png",
            Some(Ok("http://tauri.localhost")),
        );
        assert_eq!(good_md.status(), StatusCode::OK);
        assert_eq!(
            good_md
                .headers()
                .get(header::VARY)
                .and_then(|v| v.to_str().ok()),
            Some("Origin")
        );

        let bad_book = handle_bookasset_request_checked(
            Some(scope),
            &Method::GET,
            "/missing",
            Some(Ok("https://evil.example")),
        );
        assert_eq!(bad_book.status(), StatusCode::FORBIDDEN);
    }
}

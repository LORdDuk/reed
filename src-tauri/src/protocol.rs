use reader_core::{read_scoped_asset, CoreError, WorkspaceScope};
use tauri::http::{header, Method, Response, StatusCode};

/// Serve strictly scoped local image assets for the `mdasset` custom protocol.
pub fn handle_mdasset_request(
    scope: Option<WorkspaceScope>,
    method: &Method,
    uri_path: &str,
) -> Response<Vec<u8>> {
    if method != Method::GET {
        return plain_error_response(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
    }

    let Some(scope) = scope else {
        return plain_error_response(StatusCode::FORBIDDEN, "No active workspace");
    };

    let rel_path = uri_path.trim_start_matches('/');
    match read_scoped_asset(scope.asset_root(), rel_path) {
        Ok(asset) => {
            let mut builder = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, asset.mime_type)
                .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                .header(header::CACHE_CONTROL, "no-store");

            if asset.mime_type == "image/svg+xml" {
                builder = builder.header(
                    header::CONTENT_SECURITY_POLICY,
                    "default-src 'none'; style-src 'unsafe-inline'",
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
        assert!(svg_res
            .headers()
            .contains_key(header::CONTENT_SECURITY_POLICY));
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
            handle_mdasset_request(
                Some(scope.clone()),
                &Method::GET,
                "/../outside/secret.png"
            )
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
}

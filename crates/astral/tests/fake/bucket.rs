//! A pretend bucket, as strict as a real one about how it's asked.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::header::{CONTENT_LENGTH, RANGE};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};

/// The smallest picture there is.
pub const DOT: &[u8] = include_bytes!("dot.png");

#[derive(Default)]
pub struct FakeBucket {
    pub files: Mutex<BTreeMap<String, Vec<u8>>>,
    pub down: AtomicBool,
    /// The line breaks once, after this much of a file. 0 for never.
    pub breaks_after: AtomicUsize,
    /// From where on each file was asked for with a link.
    pub linked: Mutex<Vec<usize>>,
}

impl FakeBucket {
    pub fn names(&self) -> Vec<String> {
        self.files.lock().unwrap().keys().cloned().collect()
    }
}

pub fn pages(pictures: Arc<FakeBucket>, library: Arc<FakeBucket>) -> Router {
    let bucket = |bucket| any(asked).with_state(bucket);
    Router::new()
        .route("/pictures/{*file}", bucket(pictures))
        .route("/library/{*file}", bucket(library))
        .layer(DefaultBodyLimit::disable())
}

/// What a link gets, which has all it needs in it.
fn linked(bucket: &FakeBucket, link: &Uri, file: &str, headers: &HeaderMap) -> Response {
    let query = link.query().unwrap_or_default();
    for part in [
        "X-Amz-Credential=bucket-id%2F",
        "X-Amz-Expires=",
        "X-Amz-Signature=",
    ] {
        assert!(query.contains(part), "{link}");
    }
    if bucket.down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let Some(bytes) = bucket.files.lock().unwrap().get(file).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let from = headers.get(RANGE).map_or(0, |range| {
        let range = range.to_str().unwrap().strip_prefix("bytes=").unwrap();
        range.strip_suffix('-').unwrap().parse().unwrap()
    });
    bucket.linked.lock().unwrap().push(from);
    let status = match from {
        0 => StatusCode::OK,
        _ => StatusCode::PARTIAL_CONTENT,
    };
    let bytes = Bytes::from(bytes).slice(from..);
    match bucket.breaks_after.swap(0, Ordering::SeqCst) {
        0 => (status, bytes).into_response(),
        some => {
            let size = [(CONTENT_LENGTH, bytes.len())];
            let some = bytes.slice(..some);
            let parts = futures_util::stream::iter([true, false]).then(move |goes| {
                let some = some.clone();
                async move {
                    if goes {
                        return Ok(some);
                    }
                    // Broken right away, not even the first part would leave.
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    Err(std::io::Error::other("the line broke"))
                }
            });
            let body = Body::from_stream(parts);
            (status, size, body).into_response()
        }
    }
}

async fn asked(
    State(bucket): State<Arc<FakeBucket>>,
    method: Method,
    link: Uri,
    Path(file): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !headers.contains_key("authorization") {
        return linked(&bucket, &link, &file, &headers);
    }
    let hash = Sha256::digest(&body);
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    let signed = headers["authorization"].to_str().unwrap();
    assert!(signed.starts_with("AWS4-HMAC-SHA256 Credential=bucket-id/"));
    assert!(!signed.contains("bucket-secret"));
    assert_eq!(headers["x-amz-content-sha256"], hash.as_str());
    if bucket.down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let mut files = bucket.files.lock().unwrap();
    match method {
        Method::PUT => {
            files.insert(file, body.to_vec());
            StatusCode::OK.into_response()
        }
        Method::GET => match files.get(&file) {
            Some(bytes) => bytes.clone().into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        },
        Method::DELETE => {
            files.remove(&file);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

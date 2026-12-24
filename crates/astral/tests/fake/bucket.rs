//! A pretend bucket, as strict as a real one about how it's asked.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use sha2::{Digest, Sha256};

/// The smallest picture there is.
pub const DOT: &[u8] = include_bytes!("dot.png");

#[derive(Default)]
pub struct FakeBucket {
    pub files: Mutex<BTreeMap<String, Vec<u8>>>,
    pub down: AtomicBool,
}

impl FakeBucket {
    pub fn names(&self) -> Vec<String> {
        self.files.lock().unwrap().keys().cloned().collect()
    }
}

pub fn pages(bucket: Arc<FakeBucket>) -> Router {
    Router::new()
        .route("/pictures/{*file}", any(asked))
        .layer(DefaultBodyLimit::disable())
        .with_state(bucket)
}

async fn asked(
    State(bucket): State<Arc<FakeBucket>>,
    method: Method,
    Path(file): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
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

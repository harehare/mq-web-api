//! Kept in its own test binary: `tracing` caches which events are enabled for
//! the whole process, so capturing logs next to other tests is unreliable.

use std::{
    io::Write,
    sync::{Arc, Mutex},
};

use axum::{body::Body, http::Request};
use mq_web_api::{Config, RateLimiter, routes::create_router};
use tower::ServiceExt;

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl Write for LogBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn test_request_span_leaves_query_text_out() {
    let logs = LogBuffer::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let config = Config::default();
    let rate_limiter = Arc::new(RateLimiter::new(config.rate_limit.clone()));
    let router = create_router(&config, rate_limiter, None);

    // Shorthand route, unmatched path and query string.
    for uri in [
        "/secret_shorthand",
        "/secret_unmatched/more",
        "/api/v1/query?query=secret_param",
    ] {
        let request = Request::builder()
            .method("POST")
            .uri(uri)
            .body(Body::from("# title"))
            .unwrap();
        router.clone().oneshot(request).await.unwrap();
    }

    let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("path=/{query}"), "{logs}");
    assert!(logs.contains("path=<unmatched>"), "{logs}");
    assert!(!logs.contains("secret"), "{logs}");
}

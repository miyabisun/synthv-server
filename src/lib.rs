//! `synthv-server` library: HTTP router, MCP endpoint, bridge IPC, `.svp` builder, and WAV validator.

pub mod bridge;
pub mod export;
pub mod macos_ax;
pub mod mcp;
pub mod protocol;
pub mod svp;
pub mod wav;

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use tower_http::trace::TraceLayer;

use crate::{bridge::Bridge, export::Exporter, protocol::validate_export_name};

#[derive(Clone)]
struct AppState {
    bridge: Arc<dyn Bridge>,
    exporter: Arc<dyn Exporter>,
}

/// Builds the Axum application router with `/healthz`, `/exports/{filename}`, and `/mcp`.
pub fn app(bridge: Arc<dyn Bridge>, exporter: Arc<dyn Exporter>) -> Router {
    let state = AppState {
        bridge: Arc::clone(&bridge),
        exporter: Arc::clone(&exporter),
    };
    Router::new()
        .route("/healthz", get(healthz))
        .route("/exports/{filename}", get(download_export))
        .merge(mcp::endpoint(bridge, exporter))
        .with_state(state)
        .layer(TraceLayer::new_for_http())
}

async fn healthz(State(state): State<AppState>) -> impl IntoResponse {
    let status = state.bridge.status().await;
    Json(status)
}

async fn download_export(State(state): State<AppState>, Path(filename): Path<String>) -> Response {
    let Ok(stem) = validate_export_name(&filename) else {
        return (StatusCode::BAD_REQUEST, "invalid export filename").into_response();
    };
    let wav_name = format!("{stem}.wav");
    let path = state.exporter.export_dir().join(&wav_name);
    match tokio::fs::read(&path).await {
        Ok(bytes) => (StatusCode::OK, [(header::CONTENT_TYPE, "audio/wav")], bytes).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "export file not found").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{BridgeStatus, ProcessInfo},
        export::{ExportRequest, ExportResult},
        protocol::ProtocolError,
    };
    use axum::{body::Body, http::Request};
    use serde_json::{Value, json};
    use std::{future::Future, path::PathBuf, pin::Pin};
    use tempfile::TempDir;
    use tower::ServiceExt;

    struct DummyBridge;
    impl Bridge for DummyBridge {
        fn send<'a>(
            &'a self,
            action: &'a str,
            _params: Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, ProtocolError>> + Send + 'a>> {
            Box::pin(async move { Ok(json!({"action": action})) })
        }
        fn status(&self) -> Pin<Box<dyn Future<Output = BridgeStatus> + Send + '_>> {
            Box::pin(async {
                BridgeStatus {
                    synthv: ProcessInfo {
                        running: true,
                        pid: Some(42),
                        rss_kb: Some(40_000),
                    },
                    bridge_connected: true,
                    accessibility_trusted: true,
                    heartbeat: None,
                    bridge_dir: "/tmp/test".to_owned(),
                }
            })
        }
        fn ensure_ready(
            &self,
        ) -> Pin<Box<dyn Future<Output = Result<BridgeStatus, ProtocolError>> + Send + '_>>
        {
            Box::pin(async { Ok(self.status().await) })
        }
    }

    struct DummyExporter {
        dir: PathBuf,
    }
    impl Exporter for DummyExporter {
        fn export_wav(
            &self,
            _request: ExportRequest,
        ) -> Pin<Box<dyn Future<Output = Result<ExportResult, ProtocolError>> + Send + '_>>
        {
            Box::pin(async { Err(ProtocolError::Io("not used".to_owned())) })
        }
        fn export_dir(&self) -> &std::path::Path {
            &self.dir
        }
    }

    #[tokio::test]
    async fn healthz_and_exports_endpoints_work() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("sample.wav"), b"RIFFDATA").unwrap();

        let router = app(
            Arc::new(DummyBridge),
            Arc::new(DummyExporter {
                dir: tmp.path().to_path_buf(),
            }),
        );

        let resp = router
            .clone()
            .oneshot(Request::get("/healthz").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "/healthz should return 200");

        let resp = router
            .clone()
            .oneshot(
                Request::get("/exports/sample.wav")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "existing wav should be downloadable"
        );

        let resp = router
            .oneshot(
                Request::get("/exports/..%2Fsecret.wav")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "path traversal attempt must return 400"
        );
    }
}

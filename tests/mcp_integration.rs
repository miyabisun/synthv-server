//! Integration tests for the `/mcp` streamable HTTP endpoint.

use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
};

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use synthv_server::{
    app,
    bridge::{Bridge, BridgeStatus, ProcessInfo},
    export::{ExportRequest, ExportResult, Exporter},
    protocol::ProtocolError,
    wav::WavInfo,
};
use tempfile::TempDir;
use tower::ServiceExt;

struct MockBridge {
    calls: Mutex<Vec<(String, Value)>>,
    note_count: u64,
    synthv_running: bool,
}

impl MockBridge {
    fn new(note_count: u64, synthv_running: bool) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            note_count,
            synthv_running,
        }
    }
}

impl Bridge for MockBridge {
    fn send<'a>(
        &'a self,
        action: &'a str,
        params: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, ProtocolError>> + Send + 'a>> {
        Box::pin(async move {
            if !self.synthv_running {
                return Err(ProtocolError::SynthVNotRunning);
            }
            self.calls
                .lock()
                .unwrap()
                .push((action.to_owned(), params.clone()));
            match action {
                "list_tracks" => Ok(json!([{
                    "track_id": 1,
                    "name": "Lead Vocal",
                    "note_count": self.note_count,
                }])),
                "add_notes" => Ok(json!({
                    "track_id": params["track_id"],
                    "added_note_ids": [1],
                    "total_notes": 1,
                })),
                _ => Ok(json!({"ok": true, "action": action})),
            }
        })
    }

    fn status(&self) -> Pin<Box<dyn Future<Output = BridgeStatus> + Send + '_>> {
        let running = self.synthv_running;
        Box::pin(async move {
            BridgeStatus {
                synthv: ProcessInfo {
                    running,
                    pid: running.then_some(10226),
                    rss_kb: running.then_some(42_448),
                },
                bridge_connected: running,
                accessibility_trusted: running,
                heartbeat: None,
                bridge_dir: "/tmp/mock".to_owned(),
            }
        })
    }

    fn ensure_ready(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<BridgeStatus, ProtocolError>> + Send + '_>> {
        Box::pin(async { Ok(self.status().await) })
    }
}

struct MockExporter {
    dir: PathBuf,
}

impl Exporter for MockExporter {
    fn export_wav(
        &self,
        request: ExportRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ExportResult, ProtocolError>> + Send + '_>> {
        let dir = self.dir.clone();
        Box::pin(async move {
            let filename = format!("{}.wav", request.filename.trim_end_matches(".wav"));
            Ok(ExportResult {
                path: dir.join(&filename).display().to_string(),
                download_path: format!("/exports/{filename}"),
                filename,
                wav: WavInfo {
                    file_size_bytes: 144_044,
                    audio_format: 1,
                    channels: 1,
                    sample_rate: 48_000,
                    bits_per_sample: 24,
                    data_size_bytes: 144_000,
                    duration_seconds: 1.0,
                },
            })
        })
    }

    fn export_dir(&self) -> &Path {
        &self.dir
    }
}

async fn post_mcp(router: &axum::Router, body: Value) -> Value {
    let req = Request::post("/mcp")
        .header(header::HOST, "brain.local:5019")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "MCP JSON-RPC endpoint should respond 200 OK"
    );
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    if let Some(json_line) = text.lines().find_map(|l| l.strip_prefix("data: ")) {
        serde_json::from_str(json_line).unwrap()
    } else {
        serde_json::from_str(&text).unwrap()
    }
}

#[tokio::test]
async fn mcp_lists_all_crud_and_export_tools() {
    let tmp = TempDir::new().unwrap();
    let router = app(
        Arc::new(MockBridge::new(1, true)),
        Arc::new(MockExporter {
            dir: tmp.path().to_path_buf(),
        }),
    );

    let resp = post_mcp(
        &router,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}),
    )
    .await;
    let names: Vec<&str> = resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();

    for expected in [
        "synthv_status",
        "synthv_ensure_ready",
        "synthv_get_project",
        "synthv_set_tempo",
        "synthv_remove_tempo",
        "synthv_set_meter",
        "synthv_remove_meter",
        "synthv_list_tracks",
        "synthv_add_track",
        "synthv_update_track",
        "synthv_remove_track",
        "synthv_get_notes",
        "synthv_add_notes",
        "synthv_update_notes",
        "synthv_remove_notes",
        "synthv_get_parameter",
        "synthv_set_parameter_points",
        "synthv_remove_parameter_points",
        "synthv_generate_svp",
        "synthv_export_wav",
    ] {
        assert!(
            names.contains(&expected),
            "tools/list should contain {expected}"
        );
    }
}

#[tokio::test]
async fn mcp_rejects_empty_track_export_and_invalid_note_params() {
    let tmp = TempDir::new().unwrap();
    let router = app(
        Arc::new(MockBridge::new(0, true)),
        Arc::new(MockExporter {
            dir: tmp.path().to_path_buf(),
        }),
    );

    // Empty track export must fail with isError=true without invoking exporter
    let export_resp = post_mcp(
        &router,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "synthv_export_wav",
                "arguments": { "filename": "empty_test" }
            }
        }),
    )
    .await;
    assert_eq!(
        export_resp["result"]["isError"], true,
        "exporting project with 0 notes must return isError=true"
    );

    // Invalid pitch (> 127) must fail validation before hitting bridge
    let bad_note = post_mcp(
        &router,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "synthv_add_notes",
                "arguments": {
                    "track_id": 1,
                    "notes": [{
                        "lyrics": "ら",
                        "onset_beats": 0.0,
                        "duration_beats": 1.0,
                        "pitch": 200
                    }]
                }
            }
        }),
    )
    .await;
    assert_eq!(
        bad_note["result"]["isError"], true,
        "pitch > 127 must return isError=true"
    );
}

#[tokio::test]
async fn mcp_generates_svp_and_exports_non_empty_project() {
    let tmp = TempDir::new().unwrap();
    let router = app(
        Arc::new(MockBridge::new(2, true)),
        Arc::new(MockExporter {
            dir: tmp.path().to_path_buf(),
        }),
    );

    let svp_resp = post_mcp(
        &router,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "synthv_generate_svp",
                "arguments": {
                    "filename": "moca_demo",
                    "notes": [{
                        "lyrics": "あ",
                        "onset_beats": 0.0,
                        "duration_beats": 1.0,
                        "pitch": 60
                    }]
                }
            }
        }),
    )
    .await;
    assert_ne!(
        svp_resp["result"]["isError"], true,
        "synthv_generate_svp should succeed"
    );
    assert!(
        tmp.path().join("moca_demo.svp").is_file(),
        "generated .svp file must exist on disk"
    );

    let export_resp = post_mcp(
        &router,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "synthv_export_wav",
                "arguments": { "filename": "moca_demo" }
            }
        }),
    )
    .await;
    assert_ne!(
        export_resp["result"]["isError"], true,
        "export on non-empty project should succeed"
    );
}

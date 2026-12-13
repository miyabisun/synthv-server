//! File-based atomic IPC bridge between `synthv-server` and the `SynthV` Lua script.

use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::protocol::{
    BridgeHeartbeat, BridgeRequest, BridgeResponse, ProtocolError, decode_bridge_response,
    is_heartbeat_fresh,
};

/// Observed status of the Synthesizer V Studio host process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProcessInfo {
    pub running: bool,
    pub pid: Option<u32>,
    pub rss_kb: Option<u64>,
}

/// Combined health and runtime status of `SynthV` and its Lua bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BridgeStatus {
    pub synthv: ProcessInfo,
    pub bridge_connected: bool,
    pub heartbeat: Option<BridgeHeartbeat>,
    pub bridge_dir: String,
}

/// Abstraction for checking whether Synthesizer V Studio is running.
pub trait ProcessChecker: Send + Sync {
    fn check(&self) -> Pin<Box<dyn Future<Output = ProcessInfo> + Send + '_>>;
}

/// Default process checker using `pgrep` and `ps`.
#[derive(Debug, Default)]
pub struct SystemProcessChecker;

impl ProcessChecker for SystemProcessChecker {
    fn check(&self) -> Pin<Box<dyn Future<Output = ProcessInfo> + Send + '_>> {
        Box::pin(async {
            let output = tokio::process::Command::new("pgrep")
                .args(["-f", "synthv-studio"])
                .output()
                .await;
            let Ok(output) = output else {
                return ProcessInfo {
                    running: false,
                    pid: None,
                    rss_kb: None,
                };
            };
            if !output.status.success() {
                return ProcessInfo {
                    running: false,
                    pid: None,
                    rss_kb: None,
                };
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            let pid = stdout
                .lines()
                .find_map(|line| line.trim().parse::<u32>().ok());
            let Some(pid) = pid else {
                return ProcessInfo {
                    running: false,
                    pid: None,
                    rss_kb: None,
                };
            };

            let rss_kb = tokio::process::Command::new("ps")
                .args(["-o", "rss=", "-p", &pid.to_string()])
                .output()
                .await
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .trim()
                        .parse::<u64>()
                        .ok()
                });

            ProcessInfo {
                running: true,
                pid: Some(pid),
                rss_kb,
            }
        })
    }
}

/// Abstraction for automatically starting the Lua bridge inside Synthesizer V Studio.
pub trait BridgeStarter: Send + Sync {
    fn start_bridge(&self) -> Pin<Box<dyn Future<Output = Result<(), ProtocolError>> + Send + '_>>;
}

/// Starts `SynthVServerBridge.lua` via macOS menu bar (`Scripts > SynthV Server > Start Bridge`).
#[derive(Debug, Default)]
pub struct MacOsBridgeStarter;

/// Builds the `AppleScript` to click `Scripts > SynthV Server > Start Bridge` (English or Japanese UI).
#[must_use]
pub fn build_start_bridge_applescript() -> &'static str {
    r#"tell application "Synthesizer V Studio 2 Pro" to activate
delay 0.3
tell application "System Events"
  tell process "synthv-studio"
    set scriptMenu to missing value
    repeat with mbi in menu bar items of menu bar 1
      set mname to name of mbi
      if mname is "Scripts" or mname is "スクリプト" then
        set scriptMenu to menu 1 of mbi
        exit repeat
      end if
    end repeat
    if scriptMenu is missing value then
      error "Scripts menu not found in Synthesizer V Studio 2 Pro"
    end if
    set catItem to missing value
    repeat with mi in menu items of scriptMenu
      try
        if name of mi is "SynthV Server" then
          set catItem to mi
          exit repeat
        end if
      end try
    end repeat
    if catItem is missing value then
      repeat with mi in menu items of scriptMenu
        try
          set n to name of mi
          if n contains "Rescan" or n contains "再読み込み" then
            click mi
            delay 0.5
            exit repeat
          end if
        end try
      end repeat
      repeat with mi in menu items of scriptMenu
        try
          if name of mi is "SynthV Server" then
            set catItem to mi
            exit repeat
          end if
        end try
      end repeat
    end if
    if catItem is missing value then
      error "Menu item 'SynthV Server' not found under Scripts"
    end if
    click menu item "Start Bridge" of menu 1 of catItem
  end tell
end tell"#
}

impl BridgeStarter for MacOsBridgeStarter {
    fn start_bridge(&self) -> Pin<Box<dyn Future<Output = Result<(), ProtocolError>> + Send + '_>> {
        Box::pin(async {
            let fut = tokio::process::Command::new("osascript")
                .args(["-e", build_start_bridge_applescript()])
                .output();
            let output = tokio::time::timeout(Duration::from_secs(6), fut)
                .await
                .map_err(|_| {
                    ProtocolError::BridgeNotRunning(
                        "auto-start via AppleScript timed out (grant Accessibility permission to synthv-server)".to_owned(),
                    )
                })?
                .map_err(|e| ProtocolError::Io(format!("failed to invoke osascript: {e}")))?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                return Err(ProtocolError::BridgeNotRunning(format!(
                    "auto-start failed (grant Accessibility permission to synthv-server): {stderr}"
                )));
            }
            Ok(())
        })
    }
}

/// Abstract bridge interface so MCP handlers and tests do not depend on filesystem I/O.
pub trait Bridge: Send + Sync {
    fn send<'a>(
        &'a self,
        action: &'a str,
        params: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, ProtocolError>> + Send + 'a>>;

    fn status(&self) -> Pin<Box<dyn Future<Output = BridgeStatus> + Send + '_>>;

    fn ensure_ready(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<BridgeStatus, ProtocolError>> + Send + '_>>;
}

/// Atomic file-based IPC bridge communicating with `SynthVServerBridge.lua`.
pub struct FileBridge {
    bridge_dir: PathBuf,
    timeout: Duration,
    poll_interval: Duration,
    heartbeat_max_age_secs: u64,
    auto_start_wait: Duration,
    process_checker: Arc<dyn ProcessChecker>,
    bridge_starter: Option<Arc<dyn BridgeStarter>>,
    request_lock: Mutex<()>,
}

impl FileBridge {
    /// Creates a new `FileBridge` using the given directory.
    #[must_use]
    pub fn new(bridge_dir: PathBuf, process_checker: Arc<dyn ProcessChecker>) -> Self {
        Self {
            bridge_dir,
            timeout: Duration::from_secs(10),
            poll_interval: Duration::from_millis(25),
            heartbeat_max_age_secs: 6,
            auto_start_wait: Duration::from_secs(4),
            process_checker,
            bridge_starter: None,
            request_lock: Mutex::new(()),
        }
    }

    /// Attaches a `BridgeStarter` used to auto-start the Lua bridge when disconnected.
    #[must_use]
    pub fn with_bridge_starter(mut self, starter: Arc<dyn BridgeStarter>) -> Self {
        self.bridge_starter = Some(starter);
        self
    }

    /// Overrides the per-request response timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Overrides the maximum acceptable heartbeat age in seconds.
    #[must_use]
    pub fn with_heartbeat_max_age_secs(mut self, secs: u64) -> Self {
        self.heartbeat_max_age_secs = secs;
        self
    }

    /// Overrides how long to wait for a heartbeat after auto-starting the bridge.
    #[must_use]
    pub fn with_auto_start_wait(mut self, wait: Duration) -> Self {
        self.auto_start_wait = wait;
        self
    }

    #[must_use]
    pub fn requests_dir(&self) -> PathBuf {
        self.bridge_dir.join("requests")
    }

    #[must_use]
    pub fn responses_dir(&self) -> PathBuf {
        self.bridge_dir.join("responses")
    }

    #[must_use]
    pub fn heartbeat_path(&self) -> PathBuf {
        self.bridge_dir.join("heartbeat.json")
    }

    async fn ensure_dirs(&self) -> Result<(), ProtocolError> {
        tokio::fs::create_dir_all(self.requests_dir())
            .await
            .map_err(|e| ProtocolError::Io(format!("failed to create requests dir: {e}")))?;
        tokio::fs::create_dir_all(self.responses_dir())
            .await
            .map_err(|e| ProtocolError::Io(format!("failed to create responses dir: {e}")))?;
        Ok(())
    }

    async fn read_heartbeat(&self) -> Option<BridgeHeartbeat> {
        let raw = tokio::fs::read_to_string(self.heartbeat_path())
            .await
            .ok()?;
        serde_json::from_str::<BridgeHeartbeat>(&raw).ok()
    }

    async fn is_bridge_alive(&self) -> bool {
        let now = unix_now_secs();
        self.read_heartbeat()
            .await
            .is_some_and(|hb| is_heartbeat_fresh(&hb, now, self.heartbeat_max_age_secs))
    }

    async fn ensure_bridge_connected(&self) -> Result<(), ProtocolError> {
        if self.is_bridge_alive().await {
            return Ok(());
        }
        if let Some(starter) = &self.bridge_starter {
            starter.start_bridge().await?;
            let deadline = Instant::now() + self.auto_start_wait;
            while Instant::now() < deadline {
                if self.is_bridge_alive().await {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            return Err(ProtocolError::BridgeNotRunning(
                "auto-start ran but heartbeat did not appear in time".to_owned(),
            ));
        }

        let now = unix_now_secs();
        match self.read_heartbeat().await {
            Some(hb) => Err(ProtocolError::BridgeNotRunning(format!(
                "heartbeat stale or stopped (status={}, age={}s)",
                hb.status,
                now.saturating_sub(hb.timestamp)
            ))),
            None => Err(ProtocolError::BridgeNotRunning(
                "heartbeat.json not found".to_owned(),
            )),
        }
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

async fn atomic_write(path: &Path, content: &[u8]) -> Result<(), ProtocolError> {
    let tmp_path = path.with_extension("json.tmp");
    tokio::fs::write(&tmp_path, content)
        .await
        .map_err(|e| ProtocolError::Io(format!("failed to write {}: {e}", tmp_path.display())))?;
    tokio::fs::rename(&tmp_path, path)
        .await
        .map_err(|e| ProtocolError::Io(format!("failed to rename to {}: {e}", path.display())))?;
    Ok(())
}

impl Bridge for FileBridge {
    fn send<'a>(
        &'a self,
        action: &'a str,
        params: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, ProtocolError>> + Send + 'a>> {
        Box::pin(async move {
            let _guard = self.request_lock.lock().await;

            let proc_info = self.process_checker.check().await;
            if !proc_info.running {
                return Err(ProtocolError::SynthVNotRunning);
            }

            self.ensure_bridge_connected().await?;

            self.ensure_dirs().await?;

            let req_id = Uuid::new_v4().to_string();
            let request = BridgeRequest {
                id: req_id.clone(),
                action: action.to_owned(),
                params,
            };
            let payload = serde_json::to_vec(&request)
                .map_err(|e| ProtocolError::Io(format!("failed to serialize request: {e}")))?;

            let req_path = self.requests_dir().join("pending.json");
            let resp_path = self.responses_dir().join(format!("{req_id}.json"));
            atomic_write(&req_path, &payload).await?;

            let deadline = Instant::now() + self.timeout;
            loop {
                if let Ok(raw) = tokio::fs::read_to_string(&resp_path).await {
                    let _ = tokio::fs::remove_file(&resp_path).await;
                    let response: BridgeResponse = serde_json::from_str(&raw).map_err(|e| {
                        ProtocolError::Io(format!("invalid JSON in bridge response: {e}"))
                    })?;
                    return decode_bridge_response(response, &req_id);
                }

                if Instant::now() >= deadline {
                    let _ = tokio::fs::remove_file(&req_path).await;
                    return Err(ProtocolError::Timeout(format!(
                        "action '{action}' did not complete within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                tokio::time::sleep(self.poll_interval).await;
            }
        })
    }

    fn status(&self) -> Pin<Box<dyn Future<Output = BridgeStatus> + Send + '_>> {
        Box::pin(async move {
            let synthv = self.process_checker.check().await;
            let heartbeat = self.read_heartbeat().await;
            let now = unix_now_secs();
            let bridge_connected = synthv.running
                && heartbeat
                    .as_ref()
                    .is_some_and(|hb| is_heartbeat_fresh(hb, now, self.heartbeat_max_age_secs));

            BridgeStatus {
                synthv,
                bridge_connected,
                heartbeat,
                bridge_dir: self.bridge_dir.display().to_string(),
            }
        })
    }

    fn ensure_ready(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<BridgeStatus, ProtocolError>> + Send + '_>> {
        Box::pin(async move {
            let _guard = self.request_lock.lock().await;
            if !self.process_checker.check().await.running {
                let status = tokio::process::Command::new("open")
                    .args(["-a", "Synthesizer V Studio 2 Pro"])
                    .status()
                    .await
                    .map_err(|e| ProtocolError::Io(format!("failed to launch SynthV: {e}")))?;
                if !status.success() {
                    return Err(ProtocolError::SynthVNotRunning);
                }
                let deadline = Instant::now() + Duration::from_secs(15);
                while Instant::now() < deadline {
                    if self.process_checker.check().await.running {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                if !self.process_checker.check().await.running {
                    return Err(ProtocolError::SynthVNotRunning);
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            self.ensure_bridge_connected().await?;
            Ok(self.status().await)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    struct MockProcessChecker {
        running: bool,
    }

    impl ProcessChecker for MockProcessChecker {
        fn check(&self) -> Pin<Box<dyn Future<Output = ProcessInfo> + Send + '_>> {
            let running = self.running;
            Box::pin(async move {
                ProcessInfo {
                    running,
                    pid: running.then_some(12345),
                    rss_kb: running.then_some(42_000),
                }
            })
        }
    }

    fn write_heartbeat(dir: &Path, status: &str, timestamp: u64) {
        let hb = BridgeHeartbeat {
            status: status.to_owned(),
            timestamp,
            editor_version: Some("2.3.1".to_owned()),
            host_version_number: Some(131_841),
            os_type: Some("macOS".to_owned()),
            bridge_version: Some("0.1.0".to_owned()),
        };
        std::fs::write(dir.join("heartbeat.json"), serde_json::to_vec(&hb).unwrap()).unwrap();
    }

    #[tokio::test]
    async fn fails_immediately_when_synthv_not_running() {
        let tmp = TempDir::new().unwrap();
        let bridge = FileBridge::new(
            tmp.path().to_path_buf(),
            Arc::new(MockProcessChecker { running: false }),
        );
        let err = bridge.send("get_project", json!({})).await.unwrap_err();
        assert_eq!(
            err,
            ProtocolError::SynthVNotRunning,
            "stopped SynthV process must fail fast with SynthVNotRunning"
        );
    }

    #[tokio::test]
    async fn fails_immediately_when_bridge_heartbeat_missing_or_stale() {
        let tmp = TempDir::new().unwrap();
        let bridge = FileBridge::new(
            tmp.path().to_path_buf(),
            Arc::new(MockProcessChecker { running: true }),
        );
        let err = bridge.send("get_project", json!({})).await.unwrap_err();
        assert!(
            matches!(err, ProtocolError::BridgeNotRunning(_)),
            "missing heartbeat must return BridgeNotRunning"
        );

        write_heartbeat(tmp.path(), "running", 1);
        let err = bridge.send("get_project", json!({})).await.unwrap_err();
        assert!(
            matches!(err, ProtocolError::BridgeNotRunning(_)),
            "stale heartbeat must return BridgeNotRunning"
        );
    }

    #[tokio::test]
    async fn round_trips_atomic_request_and_response() {
        let tmp = TempDir::new().unwrap();
        write_heartbeat(tmp.path(), "running", unix_now_secs());
        let bridge = Arc::new(FileBridge::new(
            tmp.path().to_path_buf(),
            Arc::new(MockProcessChecker { running: true }),
        ));

        let pending_path = bridge.requests_dir().join("pending.json");
        let resp_dir = bridge.responses_dir();
        let worker = tokio::spawn(async move {
            for _ in 0..100 {
                if let Ok(raw) = tokio::fs::read_to_string(&pending_path).await {
                    let _ = tokio::fs::remove_file(&pending_path).await;
                    let req: BridgeRequest = serde_json::from_str(&raw).unwrap();
                    let resp = BridgeResponse {
                        id: req.id.clone(),
                        ok: true,
                        data: Some(json!({"echo": req.action})),
                        error: None,
                    };
                    let target = resp_dir.join(format!("{}.json", req.id));
                    atomic_write(&target, &serde_json::to_vec(&resp).unwrap())
                        .await
                        .unwrap();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });

        let data = bridge.send("get_project", json!({})).await.unwrap();
        worker.await.unwrap();
        assert_eq!(
            data,
            json!({"echo": "get_project"}),
            "bridge should return parsed data payload"
        );
    }

    #[tokio::test]
    async fn times_out_cleanly_and_cleans_pending_request() {
        let tmp = TempDir::new().unwrap();
        write_heartbeat(tmp.path(), "running", unix_now_secs());
        let bridge = FileBridge::new(
            tmp.path().to_path_buf(),
            Arc::new(MockProcessChecker { running: true }),
        )
        .with_timeout(Duration::from_millis(80));

        let err = bridge.send("slow_action", json!({})).await.unwrap_err();
        assert!(
            matches!(err, ProtocolError::Timeout(_)),
            "unanswered request must return Timeout"
        );

        let leftover: Vec<_> = std::fs::read_dir(bridge.requests_dir()).unwrap().collect();
        assert!(
            leftover.is_empty(),
            "timed-out request file must be cleaned up"
        );
    }

    struct MockBridgeStarter {
        bridge_dir: PathBuf,
        fail: bool,
    }

    impl BridgeStarter for MockBridgeStarter {
        fn start_bridge(
            &self,
        ) -> Pin<Box<dyn Future<Output = Result<(), ProtocolError>> + Send + '_>> {
            let dir = self.bridge_dir.clone();
            let fail = self.fail;
            Box::pin(async move {
                if fail {
                    return Err(ProtocolError::BridgeNotRunning(
                        "permission denied".to_owned(),
                    ));
                }
                write_heartbeat(&dir, "running", unix_now_secs());
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn auto_starts_bridge_when_disconnected_and_completes_request() {
        let tmp = TempDir::new().unwrap();
        let bridge = Arc::new(
            FileBridge::new(
                tmp.path().to_path_buf(),
                Arc::new(MockProcessChecker { running: true }),
            )
            .with_bridge_starter(Arc::new(MockBridgeStarter {
                bridge_dir: tmp.path().to_path_buf(),
                fail: false,
            })),
        );

        let pending_path = bridge.requests_dir().join("pending.json");
        let resp_dir = bridge.responses_dir();
        let worker = tokio::spawn(async move {
            for _ in 0..100 {
                if let Ok(raw) = tokio::fs::read_to_string(&pending_path).await {
                    let _ = tokio::fs::remove_file(&pending_path).await;
                    let req: BridgeRequest = serde_json::from_str(&raw).unwrap();
                    let resp = BridgeResponse {
                        id: req.id.clone(),
                        ok: true,
                        data: Some(json!({"recovered": true})),
                        error: None,
                    };
                    let target = resp_dir.join(format!("{}.json", req.id));
                    atomic_write(&target, &serde_json::to_vec(&resp).unwrap())
                        .await
                        .unwrap();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });

        let data = bridge.send("get_project", json!({})).await.unwrap();
        worker.await.unwrap();
        assert_eq!(
            data,
            json!({"recovered": true}),
            "auto-start should recover disconnected bridge and complete request"
        );
    }

    #[tokio::test]
    async fn auto_start_failure_returns_bridge_not_running_without_hanging() {
        let tmp = TempDir::new().unwrap();
        let bridge = FileBridge::new(
            tmp.path().to_path_buf(),
            Arc::new(MockProcessChecker { running: true }),
        )
        .with_bridge_starter(Arc::new(MockBridgeStarter {
            bridge_dir: tmp.path().to_path_buf(),
            fail: true,
        }));

        let err = bridge.send("get_project", json!({})).await.unwrap_err();
        assert!(
            matches!(err, ProtocolError::BridgeNotRunning(_)),
            "failed auto-start must surface BridgeNotRunning"
        );
    }
}

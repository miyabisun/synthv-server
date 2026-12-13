//! `synthv-server` executable.

use std::{env, error::Error, net::SocketAddr, path::PathBuf, sync::Arc};

use synthv_server::{
    bridge::{FileBridge, MacOsBridgeStarter, SystemProcessChecker},
    export::MacOsExporter,
};
use tokio::net::TcpListener;
use tracing::info;
use tracing_subscriber::EnvFilter;

const DEFAULT_PORT: u16 = 5019;
const DEFAULT_BRIDGE_DIR: &str = "/tmp/synthv-server";
const DEFAULT_EXPORT_DIR: &str = "/tmp/synthv-server/exports";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    if env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("synthv-server {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let bind_addr = bind_addr_from_env()?;
    let bridge_dir = env::var_os("SYNTHV_BRIDGE_DIR")
        .map_or_else(|| PathBuf::from(DEFAULT_BRIDGE_DIR), PathBuf::from);
    let export_dir = env::var_os("SYNTHV_EXPORT_DIR")
        .map_or_else(|| PathBuf::from(DEFAULT_EXPORT_DIR), PathBuf::from);
    let export_shortcut = env::var("SYNTHV_EXPORT_SHORTCUT")
        .ok()
        .filter(|s| !s.trim().is_empty());

    let bridge = Arc::new(
        FileBridge::new(bridge_dir.clone(), Arc::new(SystemProcessChecker))
            .with_bridge_starter(Arc::new(MacOsBridgeStarter)),
    );
    let exporter = Arc::new(MacOsExporter::new(export_dir.clone(), export_shortcut));

    let listener = TcpListener::bind(bind_addr).await?;
    info!(
        %bind_addr,
        bridge_dir = %bridge_dir.display(),
        export_dir = %export_dir.display(),
        "synthv-server listening"
    );

    axum::serve(listener, synthv_server::app(bridge, exporter))
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    info!("synthv-server stopped");
    Ok(())
}

fn bind_addr_from_env() -> Result<SocketAddr, Box<dyn Error>> {
    let raw = match env::var("PORT") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(env::VarError::NotUnicode(_)) => {
            return Err("PORT must be a valid Unicode integer".into());
        }
    };
    let port = match raw.as_deref() {
        None => DEFAULT_PORT,
        Some(s) => s
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0 && s.bytes().all(|b| b.is_ascii_digit()))
            .ok_or("PORT must be an integer from 1 to 65535")?,
    };
    Ok(SocketAddr::from(([0, 0, 0, 0], port)))
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}

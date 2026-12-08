//! Rotating file logs in `%LOCALAPPDATA%\Glint\logs`. At most ~5 MB on disk:
//! the active file rotates at 2.5 MB and one older file is kept.

use std::sync::OnceLock;

use flexi_logger::{Cleanup, Criterion, FileSpec, Logger, LoggerHandle, Naming, WriteMode};

static HANDLE: OnceLock<LoggerHandle> = OnceLock::new();

pub fn init() {
    let dir = crate::util::logs_dir();
    let _ = std::fs::create_dir_all(&dir);
    let default = if cfg!(debug_assertions) {
        "info, glint=debug, tao=warn, wry=warn, tauri=warn"
    } else {
        "info, tao=warn, wry=warn, tauri=warn"
    };
    // GLINT_LOG (e.g. "debug") overrides the level for troubleshooting.
    let custom = std::env::var("GLINT_LOG").ok().filter(|v| !v.trim().is_empty());
    let spec = custom.as_deref().unwrap_or(default);
    let logger = Logger::try_with_str(spec).and_then(|l| {
        l.log_to_file(FileSpec::default().directory(&dir).basename("glint").suppress_timestamp())
            .rotate(Criterion::Size(2_500_000), Naming::Numbers, Cleanup::KeepLogFiles(1))
            .write_mode(WriteMode::Direct)
            .format_for_files(flexi_logger::detailed_format)
            .append()
            .start()
    });
    match logger {
        Ok(h) => {
            let _ = HANDLE.set(h);
        }
        Err(e) => eprintln!("logger init failed: {e}"),
    }
    #[cfg(windows)]
    log::info!(
        "Glint {} starting (Windows build {})",
        env!("CARGO_PKG_VERSION"),
        crate::util::windows_build()
    );
    #[cfg(not(windows))]
    log::info!("Glint {} starting ({})", env!("CARGO_PKG_VERSION"), std::env::consts::OS);
}

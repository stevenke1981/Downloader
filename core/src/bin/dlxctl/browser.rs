//! `register-browser` and `unregister-browser`: the Native Messaging host that lets the
//! Chrome, Brave and Edge extension hand downloads to the app, for the current user only.
use crate::cli::CliError;
use crate::output;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// HOST_EXE as given (relative to the working directory), or `downloader-host` next to dlxctl.
fn host_path(host: Option<PathBuf>) -> Result<PathBuf, CliError> {
    let path = match host {
        Some(path) => path,
        None => std::env::current_exe()
            .map_err(|e| CliError::new("failed", format!("cannot locate dlxctl: {e}")))?
            .with_file_name(dlcore::browser::host_exe_name()),
    };
    std::path::absolute(&path)
        .map_err(|e| CliError::new("invalid", format!("{}: {e}", path.display())))
}

/// Writes the host manifest and registers it with every supported browser, then verifies it.
pub fn register(json: bool, host: Option<PathBuf>) -> Result<(), CliError> {
    let host = host_path(host)?;
    let manifests = dlcore::browser::register(&host)?;
    let data: Vec<Value> = manifests.iter().map(|p| path_value(p)).collect();
    output(
        json,
        "Registered browser native messaging host.",
        Value::Array(data),
    );
    Ok(())
}

/// Removes the current user's registration; entries that are already gone are not an error.
pub fn unregister(json: bool) -> Result<(), CliError> {
    dlcore::browser::unregister()?;
    output(
        json,
        "Unregistered browser native messaging host.",
        json!(true),
    );
    Ok(())
}

fn path_value(path: &Path) -> Value {
    Value::String(path.display().to_string())
}

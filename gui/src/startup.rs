//! Command-line flags, the single-instance hand-over and the local IPC server.
use dlcore::Manager;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

pub(super) fn state_dir() -> PathBuf {
    dlcore::ipc::default_state_dir()
}

/// Points the sign-in entry at this program (on) or removes it (off).
pub(super) fn set_launch_at_login(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot locate this program: {e}"))?;
    dlcore::autostart::set(enabled, &exe)
}

/// `--register-browser` / `--unregister-browser`: native messaging host manifests.
pub(super) fn browser_flags() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--unregister-browser") {
        return Some(match dlcore::browser::unregister() {
            Ok(()) => {
                println!("browser integration removed");
                0
            }
            Err(error) => {
                eprintln!("{error}");
                1
            }
        });
    }
    if args.iter().any(|a| a == "--register-browser") {
        let host = std::env::current_exe()
            .ok()
            .map(|p| p.with_file_name(dlcore::browser::host_exe_name()));
        let Some(host) = host.filter(|h| h.exists()) else {
            eprintln!(
                "{} not found next to this program",
                dlcore::browser::host_exe_name()
            );
            return Some(1);
        };
        return Some(match dlcore::browser::register(&host) {
            Ok(files) => {
                for f in files {
                    println!("registered {}", f.display());
                }
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        });
    }
    None
}

/// Hands our URLs to an app that already runs (or asks it to show itself).
/// True when one answered, so this copy has nothing left to do.
pub(super) fn hand_over(cli_urls: &[String], start_in_tray: bool) -> bool {
    use dlcore::ipc::{AddRequest, Command};
    let cmd = if cli_urls.is_empty() && start_in_tray {
        // A sign-in launch must not pop up a copy that is already running.
        Command::Ping
    } else if cli_urls.is_empty() {
        Command::Show
    } else {
        Command::Add {
            downloads: cli_urls
                .iter()
                .map(|u| AddRequest {
                    url: u.clone(),
                    ..Default::default()
                })
                .collect(),
        }
    };
    dlcore::ipc::send_to_app(&state_dir(), cmd).is_ok_and(|r| r.ok)
}

/// Local IPC for the browser extension's native host.
pub(super) fn serve_ipc(mgr: &Manager) -> Receiver<dlcore::ipc::Command> {
    let (ipc_tx, ipc_rx) = std::sync::mpsc::channel::<dlcore::ipc::Command>();
    let tx = std::sync::Mutex::new(ipc_tx);
    let r = dlcore::ipc::serve(&mgr.runtime(), &state_dir(), move |c| {
        if !matches!(c, dlcore::ipc::Command::Ping) {
            let _ = tx.lock().unwrap().send(c);
        }
        dlcore::ipc::Reply::ok()
    });
    if let Err(e) = r {
        eprintln!("IPC server failed: {e}");
    }
    ipc_rx
}

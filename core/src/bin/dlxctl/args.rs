//! Command line definition of `dlxctl` and the `help [COMMAND...] --json` word parser.
use crate::cli::ConflictArg;
use crate::modules::ModuleCommand;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "dlxctl",
    version,
    about = "Downloader remote control, crawl and local settings tools"
)]
pub struct Args {
    #[arg(long, default_value = "http://127.0.0.1:8765")]
    pub endpoint: String,
    /// Bearer token. Prefer DOWNLOADER_REMOTE_TOKEN to avoid command-line history.
    #[arg(long)]
    pub token: Option<String>,
    #[arg(long)]
    pub data_dir: Option<PathBuf>,
    /// Machine output: {"ok":true,"data":..} or {"ok":false,"error":{"code","message"}} on stdout.
    /// Exit codes: 0 ok, 1 failed, 2 usage, 3 network, 4 auth, 5 verification, 6 conflict or duplicate, 7 module.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    List,
    /// One download as JSON.
    Status {
        id: u64,
    },
    /// Wait until downloads complete. Exit status is the most severe failure.
    Wait {
        #[arg(required = true)]
        ids: Vec<u64>,
        /// Give up after this many seconds (exit 1).
        #[arg(long)]
        timeout: Option<u64>,
    },
    Add {
        url: String,
        #[arg(short, long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        paused: bool,
        #[arg(long)]
        video: bool,
        /// Download the audio of a supported site (YouTube) as MP3.
        #[arg(long, conflicts_with = "video")]
        audio: bool,
        /// Refuse (exit 6) when this URL is already queued or active.
        #[arg(long)]
        unique: bool,
        #[arg(long, allow_hyphen_values = true)]
        priority: Option<i32>,
        /// Expected digest: hex (MD5, SHA-1, SHA-256, SHA-512 by length) or b2:<hex>.
        #[arg(long)]
        checksum: Option<String>,
        /// Extra request header "Name: value" (repeatable).
        #[arg(long = "header", value_name = "NAME: VALUE")]
        headers: Vec<String>,
        /// When the file exists: rename, overwrite or skip.
        #[arg(long, value_enum)]
        on_conflict: Option<ConflictArg>,
        /// Alternative http(s) source tried when the URL fails (repeatable, max 8).
        #[arg(long = "mirror", value_name = "URL")]
        mirrors: Vec<String>,
    },
    Start {
        id: u64,
    },
    Pause {
        id: u64,
    },
    Remove {
        id: u64,
    },
    StartAll,
    PauseAll,
    /// Queue as JSON (no cookies, credentials or logs).
    Export,
    /// Add the downloads in an export file.
    Import {
        file: PathBuf,
        /// Start the imported downloads (default: add them paused).
        #[arg(long)]
        start: bool,
    },
    /// Run a headless queue manager with authenticated HTTP control until Ctrl+C.
    Serve {
        #[arg(long)]
        bind: Option<String>,
        /// Session-only credentials for this full origin (bare host means HTTPS).
        #[arg(long)]
        site_origin: Option<String>,
        #[arg(long, default_value = "")]
        username: String,
        /// Name of an environment variable holding the session password.
        #[arg(long)]
        password_env: Option<String>,
    },
    Crawl {
        url: String,
        #[arg(long, default_value_t = 1)]
        depth: usize,
        #[arg(long, default_value_t = 16)]
        pages: usize,
        #[arg(long, default_value = "")]
        proxy: String,
    },
    /// List an FTP directory. Credentials stay in memory for this invocation.
    Ftp {
        url: String,
        #[arg(long, default_value = "")]
        username: String,
        #[arg(long)]
        password_env: Option<String>,
    },
    /// Edit profiles while the GUI/headless manager is stopped.
    Site {
        #[command(subcommand)]
        command: SiteCommand,
    },
    /// Edit one-shot actions while the GUI/headless manager is stopped.
    Automation {
        #[command(subcommand)]
        command: AutomationCommand,
    },
    /// Installed modules and approvals. Edits settings while the manager is stopped.
    Modules {
        #[command(subcommand)]
        command: ModuleCommand,
    },
    GenerateToken,
    /// Register the Chrome/Brave/Edge native messaging host for the current user.
    RegisterBrowser {
        /// Path to downloader-host (default: the one next to dlxctl).
        #[arg(value_name = "HOST_EXE")]
        host: Option<PathBuf>,
    },
    /// Remove the current user's browser native messaging host registration.
    UnregisterBrowser,
    /// Check the state directory, settings, token, remote endpoint, modules and binaries.
    Doctor {
        /// Also test reachability of the supported download sites.
        #[arg(long)]
        online: bool,
    },
    /// Print the machine-readable description of every command (same as "help --json").
    Schema,
}

#[derive(Subcommand)]
pub enum SiteCommand {
    List,
    Set {
        origin: String,
        #[arg(long, default_value = "")]
        username: String,
        #[arg(long, default_value_t = 2)]
        concurrent: u32,
        #[arg(long, default_value_t = 4)]
        connections: u32,
    },
    Remove {
        origin: String,
    },
}

#[derive(Subcommand)]
pub enum AutomationCommand {
    List,
    /// UTC epoch seconds; consumed actions never repeat after a restart.
    StartAll {
        at: i64,
    },
    PauseAll {
        at: i64,
    },
    Run {
        at: i64,
        program: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Explicitly schedule operating-system shutdown. No confirmation is implied.
    Shutdown {
        at: i64,
    },
    Remove {
        id: u64,
    },
}

/// The command words of `help [COMMAND...] --json`, which has no clap form; clap's own
/// `help` subcommands (top level and nested) handle everything else unchanged.
pub fn help_json(argv: &[String]) -> Option<Vec<String>> {
    let (mut words, mut json, mut help) = (Vec::new(), false, false);
    let mut rest = argv.iter().skip(1);
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--endpoint" | "--token" | "--data-dir" if !help => {
                rest.next();
            }
            a if !help
                && ["--endpoint=", "--token=", "--data-dir="]
                    .iter()
                    .any(|p| a.starts_with(p)) => {}
            a if a.starts_with('-') => return None,
            "help" if !help => help = true,
            a if help => words.push(a.to_string()),
            _ => return None,
        }
    }
    (help && json).then_some(words)
}

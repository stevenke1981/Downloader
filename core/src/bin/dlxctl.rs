//! Queue control and local management utilities. Settings edits apply on next manager start.
#[path = "shared/cli.rs"]
mod cli;

#[path = "dlxctl/args.rs"]
mod args;
#[path = "dlxctl/browser.rs"]
mod browser;
#[path = "dlxctl/doctor.rs"]
mod doctor;
#[path = "dlxctl/local.rs"]
mod local;
#[path = "dlxctl/modules.rs"]
mod modules;
#[path = "dlxctl/queue.rs"]
mod queue;
#[path = "dlxctl/remote_client.rs"]
mod remote_client;
#[path = "shared/schema.rs"]
mod schema;
#[path = "dlxctl/serve.rs"]
mod serve;
#[path = "dlxctl/settings.rs"]
mod settings;

use args::{Args, Command, help_json};
use modules::modules_command;
use remote_client::parse_endpoint;

use clap::{CommandFactory, Parser};
use cli::{CliError, envelope_err, envelope_ok, print_json};
use dlcore::remote;
use serde_json::{Value, json};

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if let Some(words) = help_json(&argv) {
        match schema::dlxctl_schema(Args::command(), &words) {
            Ok(data) => print_envelope(data),
            Err(e) => {
                let error = CliError::new("invalid", e);
                print_json(&envelope_err(&error));
                std::process::exit(error.exit_code());
            }
        }
        return;
    }
    let args = Args::parse();
    let json = args.json;
    if let Err(error) = run(args) {
        if json {
            print_json(&envelope_err(&error));
        } else {
            eprintln!("{}", error.message);
        }
        std::process::exit(error.exit_code());
    }
}

fn print_envelope(data: Value) {
    print_json(&envelope_ok(data));
}

/// Human text, or the JSON envelope around the data.
fn output(json: bool, human: &str, data: Value) {
    if json {
        print_envelope(data);
    } else {
        println!("{human}");
    }
}
fn run(args: Args) -> Result<(), CliError> {
    let json = args.json;
    let dir = args.data_dir.unwrap_or_else(dlcore::ipc::default_state_dir);
    let token = args
        .token
        .or_else(|| std::env::var("DOWNLOADER_REMOTE_TOKEN").ok());
    let endpoint_text = args.endpoint;
    match args.command {
        Command::Doctor { online } => {
            doctor::doctor(&dir, json, token.as_deref(), &endpoint_text, online)?
        }
        Command::Schema => print_envelope(
            schema::dlxctl_schema(Args::command(), &[]).map_err(|e| CliError::new("invalid", e))?,
        ),
        Command::GenerateToken => {
            let token = remote::generate_token()?;
            output(json, &token, json!({"token": token}));
        }
        Command::Crawl {
            url,
            depth,
            pages,
            proxy,
        } => serve::crawl(json, url, depth, pages, proxy)?,
        Command::Ftp {
            url,
            username,
            password_env,
        } => serve::ftp(json, url, username, password_env)?,
        Command::Serve {
            bind,
            site_origin,
            username,
            password_env,
        } => serve::serve(&dir, json, token, bind, site_origin, username, password_env)?,
        Command::Site { command } => local::site(&dir, json, command)?,
        Command::Automation { command } => local::automation(&dir, json, command)?,
        Command::Modules { command } => modules_command(&dir, json, command)?,
        Command::Wait { ids, timeout } => queue::wait(json, token, &endpoint_text, ids, timeout)?,
        Command::RegisterBrowser { host } => browser::register(json, host)?,
        Command::UnregisterBrowser => browser::unregister(json)?,
        command => queue::remote_command(json, token, &endpoint_text, command)?,
    }
    Ok(())
}

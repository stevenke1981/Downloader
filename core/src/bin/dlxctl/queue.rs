//! Commands against a running manager's remote API: `wait` and the request each queue command sends.
use crate::args::Command;
use crate::cli::{self, CliError, parse_header};
use crate::print_envelope;
use crate::remote_client::{call, parse_body, parse_endpoint, require_token, wait_for};
use dlcore::{
    Checksum,
    task::{ConflictPolicy, validate_headers},
};
use serde_json::{Value, json};

pub fn wait(
    json: bool,
    token: Option<String>,
    endpoint_text: &str,
    ids: Vec<u64>,
    timeout: Option<u64>,
) -> Result<(), CliError> {
    let token = require_token(token)?;
    let endpoint = parse_endpoint(endpoint_text)?;
    let results = wait_for(&endpoint, &token, &ids, timeout)?;
    if json {
        let rows: Vec<Value> = results
            .iter()
            .map(|(id, status)| json!({"id": id, "status": status}))
            .collect();
        print_envelope(json!(rows));
    } else {
        for (id, status) in &results {
            println!("{id} {status}");
        }
    }
    Ok(())
}

/// Any other remote command: build the request, send it and print the response.
pub fn remote_command(
    json: bool,
    token: Option<String>,
    endpoint_text: &str,
    command: Command,
) -> Result<(), CliError> {
    let token = require_token(token)?;
    let (method, path, body) = match command {
        Command::List => (reqwest::Method::GET, "/downloads".into(), None),
        Command::Status { id } => (reqwest::Method::GET, format!("/downloads/{id}"), None),
        Command::Add {
            url,
            dir,
            paused,
            video,
            audio,
            unique,
            priority,
            checksum,
            headers,
            on_conflict,
            mirrors,
        } => {
            let mut body = json!({
                "url": url,
                "dir": dir,
                "start": !paused,
                "kind": if audio {
                    "Audio"
                } else if video {
                    "Video"
                } else {
                    "Auto"
                },
            });
            if unique {
                body["unique"] = json!(true);
            }
            if let Some(priority) = priority {
                body["priority"] = json!(priority);
            }
            if let Some(checksum) = checksum {
                if Checksum::guess(&checksum).is_none() {
                    return Err(CliError::new(
                        "invalid",
                        "--checksum must be a 32/40/64/128-character hex digest, optionally prefixed b2:",
                    ));
                }
                body["checksum"] = json!(checksum);
            }
            if !headers.is_empty() {
                let pairs = headers
                    .iter()
                    .map(|raw| parse_header(raw))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| CliError::new("invalid", e))?;
                validate_headers(&pairs).map_err(|e| CliError::new("invalid", e))?;
                body["headers"] = json!(pairs);
            }
            if !mirrors.is_empty() {
                body["mirrors"] =
                    json!(cli::check_mirrors(&mirrors).map_err(|e| CliError::new("invalid", e))?);
            }
            if let Some(policy) = on_conflict {
                body["conflict"] = json!(ConflictPolicy::from(policy));
            }
            (
                reqwest::Method::POST,
                "/downloads".into(),
                Some(body.to_string()),
            )
        }
        Command::Start { id } => (
            reqwest::Method::POST,
            format!("/downloads/{id}/start"),
            None,
        ),
        Command::Pause { id } => (
            reqwest::Method::POST,
            format!("/downloads/{id}/pause"),
            None,
        ),
        Command::Remove { id } => (reqwest::Method::DELETE, format!("/downloads/{id}"), None),
        Command::StartAll => (reqwest::Method::POST, "/start-all".into(), None),
        Command::PauseAll => (reqwest::Method::POST, "/pause-all".into(), None),
        Command::Export => (reqwest::Method::GET, "/export".into(), None),
        Command::Import { file, start } => {
            let text = std::fs::read_to_string(&file)
                .map_err(|e| CliError::new("invalid", format!("{}: {e}", file.display())))?;
            serde_json::from_str::<Value>(&text)
                .map_err(|e| CliError::new("invalid", format!("{}: {e}", file.display())))?;
            (
                reqwest::Method::POST,
                format!("/import?start={start}"),
                Some(text),
            )
        }
        _ => unreachable!(),
    };
    let endpoint = parse_endpoint(endpoint_text)?;
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let body = runtime.block_on(call(&endpoint, &token, method, &path, body))?;
    if json {
        print_envelope(parse_body(body));
    } else {
        println!("{body}");
    }
    Ok(())
}

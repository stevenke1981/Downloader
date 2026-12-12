//! HTTP client for the remote control API: requests, error mapping and `wait`.
use crate::cli::CliError;
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub fn require_token(token: Option<String>) -> Result<String, CliError> {
    token.ok_or_else(|| CliError::new("auth", "provide --token or DOWNLOADER_REMOTE_TOKEN"))
}

pub fn parse_endpoint(text: &str) -> Result<reqwest::Url, CliError> {
    let endpoint =
        reqwest::Url::parse(text).map_err(|e| CliError::new("invalid", e.to_string()))?;
    if !matches!(endpoint.scheme(), "http" | "https")
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
    {
        return Err(CliError::new(
            "invalid",
            "endpoint must be HTTP(S) without embedded credentials",
        ));
    }
    Ok(endpoint)
}

/// Server errors keep their text ("HTTP <status>: <body>"). The class comes from the body's
/// "code" when the server sends one, otherwise from the status.
pub fn http_error(status: reqwest::StatusCode, body: &str) -> CliError {
    let code = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("code")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| {
            match status.as_u16() {
                401 | 403 => "auth",
                400 | 422 => "invalid",
                408 => "network",
                409 => "conflict",
                _ => "error",
            }
            .to_string()
        });
    CliError {
        code,
        message: format!("HTTP {status}: {body}"),
    }
}

pub async fn call(
    endpoint: &reqwest::Url,
    token: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<String>,
) -> Result<String, CliError> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let mut request = client
        .request(method, endpoint.join(path).map_err(|e| e.to_string())?)
        .bearer_auth(token);
    if let Some(body) = body {
        request = request
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body);
    }
    let response = request
        .send()
        .await
        .map_err(|e| CliError::new("network", e.without_url().to_string()))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|e| CliError::new("network", e.without_url().to_string()))?;
    if !status.is_success() {
        return Err(http_error(status, &text));
    }
    Ok(text)
}

/// Response text as JSON when it parses; otherwise the raw text.
pub fn parse_body(text: String) -> Value {
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

/// Polls each download until it completes or fails. Returns the most severe failure.
pub fn wait_for(
    endpoint: &reqwest::Url,
    token: &str,
    ids: &[u64],
    timeout: Option<u64>,
) -> Result<Vec<(u64, String)>, CliError> {
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let started = Instant::now();
    let mut pending: Vec<u64> = ids.to_vec();
    let mut done: BTreeMap<u64, Result<String, CliError>> = BTreeMap::new();
    runtime.block_on(async {
        while !pending.is_empty() {
            let mut still = Vec::new();
            for id in pending {
                let path = format!("/downloads/{id}");
                match call(endpoint, token, reqwest::Method::GET, &path, None).await {
                    Err(error) => {
                        done.insert(id, Err(error));
                    }
                    Ok(text) => {
                        let snapshot = parse_body(text);
                        let status = snapshot["status"].as_str().unwrap_or("").to_string();
                        match status.as_str() {
                            "Completed" => {
                                done.insert(id, Ok(status));
                            }
                            "Error" => {
                                let message = snapshot["error"]
                                    .as_str()
                                    .unwrap_or("download failed")
                                    .to_string();
                                done.insert(id, Err(CliError::from(message)));
                            }
                            _ => still.push(id),
                        }
                    }
                }
            }
            if still.is_empty() {
                break;
            }
            if timeout.is_some_and(|secs| started.elapsed() >= Duration::from_secs(secs)) {
                for id in still {
                    done.insert(
                        id,
                        Err(CliError::new(
                            "timeout",
                            format!("timed out waiting for download {id}"),
                        )),
                    );
                }
                break;
            }
            pending = still;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    let mut results = Vec::new();
    let mut failures: Vec<(u64, CliError)> = Vec::new();
    for (id, result) in done {
        match result {
            Ok(status) => results.push((id, status)),
            Err(error) => failures.push((id, error)),
        }
    }
    if failures.is_empty() {
        return Ok(results);
    }
    let worst = failures
        .iter()
        .max_by_key(|(_, error)| error.exit_code())
        .map(|(_, error)| error.code.clone())
        .unwrap_or_default();
    let message = failures
        .iter()
        .map(|(id, error)| format!("#{id}: {}", error.message))
        .collect::<Vec<_>>()
        .join("; ");
    Err(CliError::new(&worst, message))
}

//! Commands that reach other servers or host the headless manager: `crawl`, `ftp`, `serve`.
use crate::cli::CliError;
use crate::print_envelope;
use dlcore::{
    Manager, Settings,
    grabber::{self, GrabOptions},
    remote::{self, RemoteSettings},
};
use serde_json::json;
use std::path::Path;

pub fn crawl(
    json: bool,
    url: String,
    depth: usize,
    pages: usize,
    proxy: String,
) -> Result<(), CliError> {
    let client = Settings {
        proxy,
        ..Default::default()
    }
    .build_crawl_client()?;
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let links = runtime.block_on(grabber::crawl(
        &client,
        &url,
        GrabOptions {
            max_depth: depth,
            max_pages: pages,
        },
    ))?;
    if json {
        print_envelope(json!(links));
    } else {
        for link in &links {
            println!("{link}");
        }
    }
    Ok(())
}

pub fn ftp(
    json: bool,
    url: String,
    username: String,
    password_env: Option<String>,
) -> Result<(), CliError> {
    let password = password_env
        .map(|key| {
            std::env::var(key).map_err(|_| "password environment variable is missing".to_string())
        })
        .transpose()?
        .unwrap_or_default();
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let entries = runtime.block_on(dlcore::protocols::list_ftp(&url, &username, &password))?;
    if json {
        print_envelope(json!(entries));
    } else {
        for entry in &entries {
            println!("{entry}");
        }
    }
    Ok(())
}

pub fn serve(
    dir: &Path,
    json: bool,
    token: Option<String>,
    bind: Option<String>,
    site_origin: Option<String>,
    username: String,
    password_env: Option<String>,
) -> Result<(), CliError> {
    let manager = Manager::new(dir);
    let mut settings = manager.settings();
    settings.remote = RemoteSettings {
        enabled: true,
        bind: bind.unwrap_or(settings.remote.bind),
        token: token.unwrap_or(settings.remote.token),
    };
    manager.set_settings(settings.clone())?;
    if let Some(origin) = site_origin {
        let password = password_env
            .map(|key| {
                std::env::var(key)
                    .map_err(|_| "password environment variable is missing".to_string())
            })
            .transpose()?
            .unwrap_or_default();
        manager.set_site_credentials(&origin, &username, &password)?;
    }
    let mut server = remote::serve(manager.clone(), settings.remote)?;
    eprintln!("Remote control listening on {}", server.address());
    if json {
        print_envelope(json!({"listening": server.address().to_string()}));
    }
    manager
        .runtime()
        .block_on(tokio::signal::ctrl_c())
        .map_err(|e| e.to_string())?;
    server.stop();
    drop(server);
    manager.shutdown();
    Ok(())
}

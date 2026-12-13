//! `dlxctl register-browser` / `unregister-browser`. None of these touch the real user's
//! browsers: on Windows registration writes HKCU registry keys, so only the paths that fail
//! before any write run there; elsewhere the manifests go under a temporary HOME.
use super::{Run, dlxctl, finish};
use serde_json::Value;
use std::path::Path;

fn names(commands: &Value) -> Vec<&str> {
    commands
        .as_array()
        .expect("commands")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect()
}

#[tokio::test]
async fn browser_commands_are_in_the_schema() {
    let state = tempfile::tempdir().unwrap();
    let all = finish(dlxctl(state.path(), &["help", "--json"])).await;
    assert_eq!(all.code, 0, "stderr: {}", all.stderr);
    let all = all.envelope();
    let commands = names(&all["data"]["commands"]);
    assert!(commands.contains(&"register-browser"), "{commands:?}");
    assert!(commands.contains(&"unregister-browser"), "{commands:?}");

    let one = finish(dlxctl(
        state.path(),
        &["help", "register-browser", "--json"],
    ))
    .await;
    assert_eq!(one.code, 0, "stderr: {}", one.stderr);
    let one = one.envelope();
    let args = one["data"]["args"].as_array().unwrap();
    let host = args.iter().find(|a| a["name"] == "host").expect("host arg");
    assert_eq!(host["positional"], true);
    assert_eq!(host["required"], false);
    assert_eq!(host["value_name"], "HOST_EXE");

    let extra = finish(dlxctl(state.path(), &["unregister-browser", "extra"])).await;
    assert_eq!(extra.code, 2, "a stray argument is a usage error");
}

/// The host is checked before any manifest or registry key is written, so this is safe on
/// every platform.
#[tokio::test]
async fn register_browser_rejects_a_missing_host() {
    let state = tempfile::tempdir().unwrap();
    let missing = state.path().join("absent").join("downloader-host.exe");
    for host in [missing.as_path(), state.path()] {
        let run = register(
            state.path(),
            state.path(),
            &["--json", "register-browser", path(host)],
        )
        .await;
        assert_eq!(run.code, 1, "stderr: {}", run.stderr);
        let envelope = run.envelope();
        assert_eq!(envelope["ok"], false);
        let message = envelope["error"]["message"].as_str().unwrap();
        assert!(message.contains("File not found"), "{message}");
    }
    let human = register(
        state.path(),
        state.path(),
        &["register-browser", path(&missing)],
    )
    .await;
    assert_eq!(human.code, 1);
    assert!(
        human.stdout.is_empty(),
        "errors go to stderr: {}",
        human.stdout
    );
    assert!(human.stderr.contains("File not found"), "{}", human.stderr);
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// dlxctl with HOME and the XDG config folder in `home`, so the Linux and macOS manifests
/// are written there instead of the user's profile.
async fn register(state: &Path, home: &Path, args: &[&str]) -> Run {
    let mut command = dlxctl(state, args);
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"));
    finish(command).await
}

#[cfg(not(windows))]
#[tokio::test]
async fn register_and_unregister_browser_under_temp_home() {
    let state = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let host = std::fs::canonicalize(env!("CARGO_BIN_EXE_downloader-host")).unwrap();

    // No HOST_EXE: the downloader-host next to dlxctl is registered.
    let run = register(state.path(), home.path(), &["--json", "register-browser"]).await;
    assert_eq!(run.code, 0, "stderr: {}", run.stderr);
    let envelope = run.envelope();
    let manifests: Vec<_> = envelope["data"]
        .as_array()
        .expect("manifest paths")
        .iter()
        .map(|p| std::path::PathBuf::from(p.as_str().unwrap()))
        .collect();
    // Chrome, Brave, Edge and Chromium.
    assert_eq!(manifests.len(), 4, "{manifests:?}");
    for file in &manifests {
        assert!(
            file.starts_with(home.path()),
            "{} is outside HOME",
            file.display()
        );
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(manifest["name"], dlcore::browser::HOST_NAME);
        let registered = std::fs::canonicalize(manifest["path"].as_str().unwrap()).unwrap();
        assert_eq!(registered, host);
    }

    // An explicit HOST_EXE, with human output.
    let again = register(
        state.path(),
        home.path(),
        &["register-browser", path(&host)],
    )
    .await;
    assert_eq!(again.code, 0, "stderr: {}", again.stderr);
    assert_eq!(
        again.stdout.trim(),
        "Registered browser native messaging host."
    );

    let removed = register(state.path(), home.path(), &["--json", "unregister-browser"]).await;
    assert_eq!(removed.code, 0, "stderr: {}", removed.stderr);
    assert_eq!(removed.envelope()["data"], true);
    assert!(
        manifests.iter().all(|f| !f.exists()),
        "manifests left behind"
    );

    // Already removed is not an error.
    let twice = register(state.path(), home.path(), &["unregister-browser"]).await;
    assert_eq!(twice.code, 0, "stderr: {}", twice.stderr);
    assert_eq!(
        twice.stdout.trim(),
        "Unregistered browser native messaging host."
    );
}

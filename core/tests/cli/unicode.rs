//! Unicode command-line arguments, folders and file names reach dlx and dlxctl intact
//! (CJK, accented letters, spaces and a non-BMP character). Most relevant on Windows,
//! where arguments and paths are UTF-16, but it runs everywhere.
use super::{TOKEN, dlx, dlxctl, event, finish, server, start_serve};
use std::path::{Path, PathBuf};

const FOLDER: &str = "下載 目錄 é😀";
const STATE: &str = "狀態 資料夾 ü";
const URL_NAME: &str = "網址 名稱 ö.bin";
const HEADER_NAME: &str = "標頭 檔名 å😀.bin";

fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `folder` holds exactly one visible file, `name`, with `data` in it.
fn expect_file(folder: &Path, name: &str, data: &[u8]) {
    let names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    assert_eq!(names, [name], "in {}", folder.display());
    assert_eq!(std::fs::read(folder.join(name)).unwrap(), data);
}

fn unicode_state(base: &Path) -> PathBuf {
    let state = base.join(STATE);
    std::fs::create_dir_all(&state).unwrap();
    state
}

#[tokio::test]
async fn dlx_unicode_folder_state_and_file_names() {
    let data = server::test_data(96 << 10);
    let base = tempfile::tempdir().unwrap();
    let state = unicode_state(base.path());

    // -o and DOWNLOADER_STATE_DIR are Unicode; the name comes from a percent-encoded URL path.
    let s = server::start(data.clone(), true, 0).await;
    let first = base.path().join(FOLDER).join("a");
    let url = s.url(&percent(URL_NAME));
    let run = finish(dlx(
        &state,
        &["--json", "-o", first.to_str().unwrap(), &url],
    ))
    .await;
    assert_eq!(run.code, 0, "stderr: {}", run.stderr);
    expect_file(&first, URL_NAME, &data);
    let events = run.events();
    let done = event(&events, "done");
    assert_eq!(
        PathBuf::from(done[0]["path"].as_str().unwrap()),
        first.join(URL_NAME),
        "the reported path lost the Unicode name"
    );

    // The name comes from an RFC 5987 Content-Disposition header.
    let s = server::start(data.clone(), true, 0).await;
    s.headers.lock().unwrap().push((
        "Content-Disposition".into(),
        format!(
            "attachment; filename=\"fallback.bin\"; filename*=UTF-8''{}",
            percent(HEADER_NAME)
        ),
    ));
    let second = base.path().join(FOLDER).join("b");
    let run = finish(dlx(
        &state,
        &["-q", "-o", second.to_str().unwrap(), &s.url("disposition")],
    ))
    .await;
    assert_eq!(run.code, 0, "stderr: {}", run.stderr);
    expect_file(&second, HEADER_NAME, &data);
}

#[tokio::test]
async fn dlxctl_unicode_state_folder_and_target_dir() {
    let s = server::start(server::test_data(32 << 10), true, 0).await;
    let base = tempfile::tempdir().unwrap();
    let state = unicode_state(base.path());

    // A Unicode --dir survives the queue file under a Unicode state folder.
    let (mut serve, endpoint) = start_serve(&state).await;
    let target = base.path().join(FOLDER).join("d");
    let auth = ["--json", "--endpoint", endpoint.as_str(), "--token", TOKEN];
    let url = s.url("plain.bin");
    let add = finish(dlxctl(
        &state,
        &[
            &auth[..],
            &["add", "--paused", "--dir", target.to_str().unwrap(), &url],
        ]
        .concat(),
    ))
    .await;
    assert_eq!(add.code, 0, "stderr: {}", add.stderr);
    let list = finish(dlxctl(&state, &[&auth[..], &["list"]].concat())).await;
    assert_eq!(list.code, 0, "stderr: {}", list.stderr);
    let listed = list.envelope();
    let paths: Vec<PathBuf> = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| PathBuf::from(d["path"].as_str().unwrap()))
        .collect();
    // A paused download that has not been probed yet reports its folder as the path.
    assert_eq!(paths.len(), 1, "{listed}");
    assert!(
        paths[0] == target || paths[0] == target.join("plain.bin"),
        "queue path {} lost the Unicode folder",
        paths[0].display()
    );
    // The queue is saved after the add returns; wait for it before stopping the server.
    let queue = state.join("downloads.json");
    for _ in 0..100 {
        if queue.is_file() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let _ = serve.start_kill();
    let _ = serve.wait().await;
    assert!(
        queue.is_file(),
        "the queue was not written under the Unicode state folder"
    );

    // DOWNLOADER_STATE_DIR alone selects the Unicode folder for local settings edits...
    let set = finish(dlxctl(
        &state,
        &[
            "--json",
            "site",
            "set",
            "https://files.example.org",
            "--concurrent",
            "1",
        ],
    ))
    .await;
    assert_eq!(set.code, 0, "stderr: {}", set.stderr);
    assert!(state.join("settings.json").is_file());
    // ...and --data-dir finds it again without the environment variable.
    let mut list = dlxctl(
        &state,
        &[
            "--json",
            "--data-dir",
            state.to_str().unwrap(),
            "site",
            "list",
        ],
    );
    list.env_remove("DOWNLOADER_STATE_DIR");
    let sites = finish(list).await;
    assert_eq!(sites.code, 0, "stderr: {}", sites.stderr);
    let rules = sites.envelope();
    assert!(
        rules["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["host"] == "https://files.example.org"),
        "{rules}"
    );
}

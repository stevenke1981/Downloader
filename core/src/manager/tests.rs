use super::add::usable_cookie;
use super::persistence::read_retrying;
use super::*;
use std::io::{Error, ErrorKind};

#[test]
fn remove_waits_for_worker_publication_before_resolving_output() {
    let state = tempfile::tempdir().unwrap();
    let output = state.path().join("downloads");
    std::fs::create_dir_all(&output).unwrap();
    let manager = Manager::new(state.path());
    let cancel = CancellationToken::new();
    let task = Arc::new(Mutex::new(Task {
        id: 1,
        url: "ftp://example.invalid/multi".into(),
        dir: output.clone(),
        status: Status::Downloading,
        ..Default::default()
    }));
    let worker_task = task.clone();
    let worker_cancel = cancel.clone();
    let published = output.join("late-publication");
    let worker_output = published.clone();
    let handle = manager.rt.spawn(async move {
        worker_cancel.cancelled().await;
        std::fs::create_dir_all(worker_output.join("nested")).unwrap();
        std::fs::write(worker_output.join("nested/file.bin"), b"output").unwrap();
        let mut task = worker_task.lock().unwrap();
        task.file_name = "late-publication".into();
        task.status = Status::Completed;
    });
    let staging = crate::protocols::staging_path(&task.lock().unwrap());
    std::fs::create_dir_all(&staging).unwrap();
    manager.inner.entries.lock().unwrap().push(Entry {
        task,
        limiter: Arc::new(RateLimiter::new(0)),
        cancel: Some(cancel),
        handle: Some(handle),
        speed: 0.0,
        last_bytes: 0,
    });
    manager.remove(1, true);
    let deadline = Instant::now() + Duration::from_secs(5);
    while staging.exists() {
        assert!(Instant::now() < deadline, "removal did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !published.exists(),
        "delete must inspect the task after its worker exits"
    );
    assert!(
        output.exists(),
        "empty pre-cancellation filename must not delete the root"
    );
    manager.shutdown();
}

/// An external protocol names the task early, before conflict resolution. Removing the
/// unfinished task with its file must not delete an older file of that name.
#[test]
fn remove_never_deletes_a_name_an_unfinished_external_task_only_proposed() {
    let cases = [
        ("https://github.com/o/r", "r.zip"),
        ("https://youtu.be/dQw4w9WgXcQ", "Some title.mp4"),
        (
            "https://x.com/someone/status/1234567890123456789",
            "Hello.mp4",
        ),
    ];
    for (url, name) in cases {
        for status in [
            Status::Queued,
            Status::Downloading,
            Status::Paused,
            Status::Error,
        ] {
            let state = tempfile::tempdir().unwrap();
            let output = state.path().join("downloads");
            std::fs::create_dir_all(&output).unwrap();
            std::fs::write(output.join(name), b"older download").unwrap();
            std::fs::write(output.join(format!("{name}.part")), b"unrelated").unwrap();
            let manager = Manager::new(state.path());
            let task = Arc::new(Mutex::new(Task {
                id: 1,
                url: url.into(),
                dir: output.clone(),
                file_name: name.into(),
                status,
                error: (status == Status::Error).then(|| "file exists: r.zip".into()),
                ..Default::default()
            }));
            let staging = crate::protocols::staging_path(&task.lock().unwrap());
            std::fs::create_dir_all(&staging).unwrap();
            let path = {
                let t = task.lock().unwrap();
                (t.file_name.clone(), t.dir.clone())
            };
            manager.inner.entries.lock().unwrap().push(Entry {
                task: task.clone(),
                limiter: Arc::new(RateLimiter::new(0)),
                cancel: None,
                handle: None,
                speed: 0.0,
                last_bytes: 0,
            });
            // The list must not point "open file" at the older file either.
            assert_eq!(manager.snapshots()[0].path, path.1, "{url} {status:?}");
            manager.remove(1, true);
            let deadline = Instant::now() + Duration::from_secs(5);
            while staging.exists() {
                assert!(Instant::now() < deadline, "removal did not finish");
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                std::fs::read(output.join(name)).unwrap(),
                b"older download",
                "{url} {status:?}"
            );
            assert!(
                output.join(format!("{name}.part")).exists(),
                "{url} {status:?}"
            );
            manager.shutdown();
        }
    }
}

/// A task that published its output still deletes it with the task.
#[test]
fn remove_deletes_what_a_completed_external_task_published() {
    let state = tempfile::tempdir().unwrap();
    let output = state.path().join("downloads");
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("r.zip"), b"published").unwrap();
    let manager = Manager::new(state.path());
    let task = Arc::new(Mutex::new(Task {
        id: 1,
        url: "https://github.com/o/r".into(),
        dir: output.clone(),
        file_name: "r.zip".into(),
        status: Status::Completed,
        ..Default::default()
    }));
    manager.inner.entries.lock().unwrap().push(Entry {
        task,
        limiter: Arc::new(RateLimiter::new(0)),
        cancel: None,
        handle: None,
        speed: 0.0,
        last_bytes: 0,
    });
    assert_eq!(manager.snapshots()[0].path, output.join("r.zip"));
    manager.remove(1, true);
    let deadline = Instant::now() + Duration::from_secs(5);
    while output.join("r.zip").exists() {
        assert!(Instant::now() < deadline, "removal did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    manager.shutdown();
}

/// While the .part is there, the download was not published: a file that took the final name
/// in the meantime is somebody else's.
#[test]
fn remove_keeps_a_file_that_took_the_name_of_an_unfinished_http_task() {
    for part_exists in [true, false] {
        let state = tempfile::tempdir().unwrap();
        let output = state.path().join("downloads");
        std::fs::create_dir_all(&output).unwrap();
        let (file, part) = (output.join("a.bin"), output.join("a.bin.part"));
        std::fs::write(&file, b"file").unwrap();
        if part_exists {
            std::fs::write(&part, b"partial").unwrap();
        }
        let manager = Manager::new(state.path());
        let task = Arc::new(Mutex::new(Task {
            id: 1,
            url: "http://127.0.0.1:1/a.bin".into(),
            dir: output.clone(),
            file_name: "a.bin".into(),
            status: Status::Error,
            ..Default::default()
        }));
        manager.inner.entries.lock().unwrap().push(Entry {
            task,
            limiter: Arc::new(RateLimiter::new(0)),
            cancel: None,
            handle: None,
            speed: 0.0,
            last_bytes: 0,
        });
        manager.remove(1, true);
        // Without a .part the task did publish the file (and it failed verification).
        let gone = if part_exists { &part } else { &file };
        let deadline = Instant::now() + Duration::from_secs(5);
        while gone.exists() {
            assert!(Instant::now() < deadline, "removal did not finish");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(file.exists(), part_exists);
        manager.shutdown();
    }
}

#[test]
fn usable_cookie_rules() {
    assert!(usable_cookie("sid=abc; uid=42"));
    // http 1.x accepts UTF-8 bytes in header values, so such a cookie is kept.
    assert!(usable_cookie("name=中文"));
    assert!(
        !usable_cookie("sid=a\nSet-Cookie: x=y"),
        "CR/LF must never reach a header"
    );
    assert!(
        !usable_cookie("sid=a\u{1}b"),
        "control characters are not header bytes"
    );
    assert!(
        usable_cookie(&format!("k={}", "a".repeat(8190))),
        "8192 bytes is the limit"
    );
    assert!(!usable_cookie(&format!("k={}", "a".repeat(8191))));
}

#[test]
fn state_read_retries_then_gives_up() {
    let mut calls = 0;
    let r = read_retrying(
        || {
            calls += 1;
            Err(Error::new(ErrorKind::PermissionDenied, "locked"))
        },
        5,
        Duration::ZERO,
    );
    assert!(r.is_err());
    assert_eq!(calls, 6, "one try plus five retries");

    let mut calls = 0;
    let r = read_retrying(
        || {
            calls += 1;
            if calls < 3 {
                Err(Error::new(ErrorKind::PermissionDenied, "locked"))
            } else {
                Ok(b"[]".to_vec())
            }
        },
        5,
        Duration::ZERO,
    );
    assert_eq!(r.unwrap(), Some(b"[]".to_vec()));
    assert_eq!(calls, 3);

    let mut calls = 0;
    let r = read_retrying(
        || {
            calls += 1;
            Err(Error::new(ErrorKind::NotFound, "gone"))
        },
        5,
        Duration::ZERO,
    );
    assert_eq!(r.unwrap(), None);
    assert_eq!(calls, 1, "a missing file is not retried");
}

#[test]
fn mirrors_must_be_http() {
    let state = tempfile::tempdir().unwrap();
    let manager = Manager::new(state.path());
    let add = |mirror: &str| {
        manager.try_add(NewDownload {
            url: "https://example.invalid/file.bin".into(),
            dir: Some(state.path().to_path_buf()),
            mirrors: vec![mirror.into()],
            start: false,
            ..Default::default()
        })
    };
    let err = add("ftp://example.invalid/file.bin").unwrap_err();
    assert!(err.starts_with("invalid mirrors:"), "{err}");
    assert!(add(" https://mirror.invalid/file.bin ").is_ok());
    manager.shutdown();
}

#[test]
fn error_after_cancel_keeps_a_paused_or_queued_task() {
    use super::scheduler::apply_result;
    for status in [Status::Paused, Status::Queued] {
        let mut t = Task {
            status,
            ..Default::default()
        };
        apply_result(&mut t, Err("connection reset".into()), true);
        assert_eq!(t.status, status);
        assert!(t.error.is_none());
    }
    // Without a cancellation, or while still downloading, an error is a real failure.
    for (status, cancelled) in [(Status::Downloading, true), (Status::Paused, false)] {
        let mut t = Task {
            status,
            ..Default::default()
        };
        apply_result(&mut t, Err("connection reset".into()), cancelled);
        assert_eq!(t.status, Status::Error);
        assert_eq!(t.error.as_deref(), Some("connection reset"));
    }
}

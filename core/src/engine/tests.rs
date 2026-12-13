use super::*;
#[test]
fn validates_content_range_syntax_and_bounds() {
    assert_eq!(content_range("bytes 10-19/100"), Some((10, 19, Some(100))));
    assert_eq!(content_range("BYTES 0-0/*"), Some((0, 0, None)));
    for bad in [
        "",
        "bytes */100",
        "items 0-0/1",
        "bytes 1-0/2",
        "bytes 0-2/2",
        "bytes 0-0/0",
        "bytes +0-0/1",
        "bytes 0-0/1/2",
        "bytes 0-18446744073709551616/*",
    ] {
        assert_eq!(content_range(bad), None, "{bad}");
    }
}

#[test]
fn same_origin_rules() {
    assert!(same_origin(
        "https://a.example/x.zip",
        "https://a.example/y/z.zip?q=1"
    ));
    assert!(
        same_origin("https://a.example/x", "https://A.example:443/x"),
        "default port and host case"
    );
    assert!(
        !same_origin("https://a.example/x", "https://cdn.example/x"),
        "different host"
    );
    assert!(
        !same_origin("https://a.example/x", "http://a.example/x"),
        "scheme downgrade"
    );
    assert!(
        !same_origin("https://a.example/x", "https://a.example:8443/x"),
        "different port"
    );
    assert!(!same_origin("https://a.example/x", "not a url"));
    assert!(!same_origin("", ""));
}

#[test]
fn cookie_hint_only_for_auth_errors_after_restart() {
    let h = with_cookie_hint("HTTP 403 Forbidden".into(), true);
    assert!(
        h.starts_with("HTTP 403 Forbidden — login cookies are not kept after a restart"),
        "{h}"
    );
    assert!(
        h.ends_with("add the download again from the browser"),
        "{h}"
    );
    assert!(
        with_cookie_hint("HTTP 401 Unauthorized".into(), true).contains("not kept after a restart")
    );
    assert_eq!(
        with_cookie_hint("HTTP 404 Not Found".into(), true),
        "HTTP 404 Not Found"
    );
    assert_eq!(
        with_cookie_hint("HTTP 403 Forbidden".into(), false),
        "HTTP 403 Forbidden"
    );
    assert_eq!(
        with_cookie_hint("connection reset".into(), true),
        "connection reset"
    );
}

#[test]
fn plan_and_steal() {
    let mut s = plan_segments(10 << 20, 4);
    assert_eq!(s.len(), 4);
    assert_eq!(s.last().unwrap().end, 10 << 20);
    for _ in 0..4 {
        claim(&mut s, true).unwrap();
    }
    // first segment finishes; its connection should split the largest remaining one
    s[0].pos = s[0].end;
    s[0].busy = false;
    s[1].pos += 100;
    let i = claim(&mut s, true).unwrap();
    assert_eq!(i, 4);
    assert_eq!(s[4].end, 10 << 20);
    assert_eq!(s[3].end, s[4].start);
    assert!(s.iter().all(|x| x.start <= x.end));
    let small = &mut vec![Seg {
        start: 0,
        pos: 0,
        end: 1000,
        busy: true,
    }];
    assert!(claim(small, true).is_none());
}

#[test]
fn full_disk_write_gets_the_disk_class() {
    let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
    let e = worker::write_error(&full);
    assert!(e.starts_with("not enough disk space: write failed:"), "{e}");
    assert_eq!(util::error_code(&e), "disk");
    let other = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let e = worker::write_error(&other);
    assert!(e.starts_with("write failed:"), "{e}");
    assert_ne!(util::error_code(&e), "disk");
}

#[test]
fn a_write_in_flight_during_a_steal_is_counted_once() {
    let total = 8 * MIN_SPLIT;
    let mut s = vec![Seg::new(0, total)];
    claim(&mut s, true).unwrap();
    // The connection reads `pos` and writes a chunk that reaches past the middle; before it can
    // record that, another connection takes the second half.
    let (at, take) = (s[0].pos, 5 * MIN_SPLIT);
    let thief = claim(&mut s, true).unwrap();
    assert_eq!((s[0].end, s[thief].start), (4 * MIN_SPLIT, 4 * MIN_SPLIT));
    advance(&mut s[0], at + take);
    assert_eq!(s[0].pos, s[0].end, "clamped to the new end");
    assert_eq!(
        s[thief].pos, s[thief].start,
        "the thief still owes its half"
    );
    check_tiling(&s, total).unwrap();
    let done: u64 = s.iter().map(|s| s.pos - s.start).sum();
    assert_eq!(done, 4 * MIN_SPLIT);
    // A chunk of nothing changes nothing, and progress never goes back.
    advance(&mut s[0], 0);
    assert!(s[0].done());
}

#[test]
fn tiling_is_exact() {
    let seg = |start, pos, end| Seg {
        start,
        pos,
        end,
        busy: false,
    };
    for (segs, total) in [
        (vec![seg(0, 0, 10)], 10),
        (vec![seg(5, 10, 10), seg(0, 3, 5)], 10),
        (vec![seg(0, 0, 0)], 0),
        (vec![seg(0, 0, 0), seg(0, 4, 4)], 4),
        (plan_segments(10 << 20, 7), 10 << 20),
    ] {
        assert_eq!(check_tiling(&segs, total), Ok(()), "{segs:?}");
    }
    for (segs, total, why) in [
        (vec![], 10, "0 of 10 bytes"),
        (vec![seg(0, 5, 9)], 10, "9 of 10 bytes"),
        (vec![seg(0, 5, 11)], 10, "11 of 10 bytes"),
        (
            vec![seg(0, 5, u64::MAX)],
            10,
            "18446744073709551615 of 10 bytes",
        ),
        (vec![seg(1, 1, 10)], 10, "gap at byte 0"),
        (vec![seg(0, 4, 4), seg(6, 6, 10)], 10, "gap at byte 4"),
        (vec![seg(0, 6, 6), seg(4, 4, 10)], 10, "overlap at byte 4"),
        (vec![seg(0, 0, 10), seg(0, 0, 10)], 10, "overlap at byte 0"),
        (vec![seg(0, 11, 10)], 10, "bad segment at byte 0"),
        (
            vec![seg(0, 5, 5), seg(5, 4, 10)],
            10,
            "bad segment at byte 5",
        ),
    ] {
        assert_eq!(check_tiling(&segs, total), Err(why.into()), "{segs:?}");
    }
}

#[path = "../../tests/server/mod.rs"]
mod server;

#[tokio::test]
async fn a_raw_utf8_disposition_names_the_published_file() {
    let data = server::test_data(64 << 10);
    let s = server::start(data.clone(), true, 0).await;
    let name = "中文 報告.txt";
    s.headers.lock().unwrap().push((
        "Content-Disposition".into(),
        format!("attachment; filename=\"{name}\""),
    ));
    let dir = tempfile::tempdir().unwrap();
    let task = Arc::new(Mutex::new(Task {
        url: s.url("file.bin"),
        dir: dir.path().into(),
        connections: 2,
        status: Status::Downloading,
        ..Default::default()
    }));
    let ctx = Ctx {
        client: crate::Settings::default().build_client().unwrap(),
        protocol_client: crate::Settings::default().build_protocol_client().unwrap(),
        global: Arc::new(RateLimiter::new(0)),
        local: Arc::new(RateLimiter::new(0)),
        retries: 2,
        cancel: CancellationToken::new(),
        verify: false,
    };
    assert_eq!(run(task.clone(), ctx).await.unwrap(), Outcome::Completed);
    assert_eq!(task.lock().unwrap().file_name, name);
    assert_eq!(std::fs::read(dir.path().join(name)).unwrap(), data);
    assert!(!dir.path().join("file.bin").exists());
}

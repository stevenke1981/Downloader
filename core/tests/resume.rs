//! Segment accounting: many connections with work stealing, pause and resume in the middle, and
//! what happens to saved progress that cannot be trusted.
mod server;

use dlcore::{Ctx, Outcome, RateLimiter, Seg, Settings, Status, Task, engine};
use sha2::Digest;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const MIB: usize = 1 << 20;

fn ctx() -> Ctx {
    Ctx {
        protocol_client: Settings::default().build_protocol_client().unwrap(),
        client: Settings::default().build_client().unwrap(),
        global: Arc::new(RateLimiter::new(0)),
        local: Arc::new(RateLimiter::new(0)),
        retries: 2,
        cancel: CancellationToken::new(),
        verify: false,
    }
}

fn task(url: String, dir: &Path, conns: u32) -> Arc<Mutex<Task>> {
    Arc::new(Mutex::new(Task {
        url,
        dir: dir.into(),
        connections: conns,
        status: Status::Downloading,
        ..Default::default()
    }))
}

fn sha(d: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(d))
}

fn seg(start: u64, pos: u64, end: u64) -> Seg {
    Seg {
        start,
        pos,
        end,
        busy: false,
    }
}

/// The segments cover `[0, total)` exactly once and no segment claims bytes outside itself.
fn check_tiling(segs: &[Seg], total: u64) {
    let mut s = segs.to_vec();
    s.sort_by_key(|s| (s.start, s.end));
    let mut at = 0;
    for s in &s {
        assert_eq!(s.start, at, "gap or overlap: {segs:?}");
        assert!(s.start <= s.pos && s.pos <= s.end, "bad segment {s:?}");
        at = s.end;
    }
    assert_eq!(at, total, "{segs:?}");
}

/// One connection's worth of tiny segments and one huge tail, so every other connection has to
/// steal from the tail again and again.
fn uneven_plan(t: &Arc<Mutex<Task>>, name: &str, total: u64, conns: u64) {
    let mut g = t.lock().unwrap();
    g.file_name = name.into();
    g.total = Some(total);
    g.etag = Some("\"v1\"".into());
    let small = 64 * 1024;
    g.segments = (0..conns - 1)
        .map(|i| Seg::new(i * small, (i + 1) * small))
        .collect();
    g.segments.push(Seg::new((conns - 1) * small, total));
    std::fs::write(g.part_path(), b"").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn stolen_segments_never_lose_or_double_count_bytes() {
    let data = server::test_data(24 * MIB + 12_345);
    let total = data.len() as u64;
    let want = sha(&data);
    let s = server::start(data, true, 0).await;
    for round in 0..8 {
        let dir = tempfile::tempdir().unwrap();
        let t = task(s.url("steal.bin"), dir.path(), 16);
        uneven_plan(&t, "steal.bin", total, 16);
        assert_eq!(
            engine::run(t.clone(), ctx()).await.unwrap(),
            Outcome::Completed
        );
        let got = std::fs::read(dir.path().join("steal.bin")).unwrap();
        assert_eq!(sha(&got), want, "round {round}");
        let t = t.lock().unwrap();
        assert!(t.segments.len() > 20, "no stealing: {}", t.segments.len());
        check_tiling(&t.segments, total);
        assert_eq!(t.downloaded(), total);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn progress_never_claims_bytes_that_are_not_in_the_part_file() {
    let data = Arc::new(server::test_data(16 * MIB + 777));
    let total = data.len() as u64;
    let s = server::start(data.to_vec(), true, 2 * MIB as u64).await;
    let dir = tempfile::tempdir().unwrap();
    let t = task(s.url("live.bin"), dir.path(), 16);
    uneven_plan(&t, "live.bin", total, 16);
    let part = t.lock().unwrap().part_path();
    let stop = Arc::new(AtomicBool::new(false));
    // What the manager does while a download runs: snapshot the task at any moment. Every
    // snapshot must be a state the download could resume from.
    let watcher = {
        let (t, data, stop) = (t.clone(), data.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut partial = 0;
            while !stop.load(Ordering::SeqCst) {
                let snap = t.lock().unwrap().segments.clone();
                let Ok(bytes) = std::fs::read(&part) else {
                    break; // published
                };
                check_tiling(&snap, total);
                for s in &snap {
                    let (a, b) = (s.start as usize, s.pos as usize);
                    assert!(
                        a == b || bytes.get(a..b) == Some(&data[a..b]),
                        "unwritten bytes claimed in {s:?}"
                    );
                }
                let done: u64 = snap.iter().map(|s| s.pos - s.start).sum();
                partial += usize::from(done > 0 && done < total);
            }
            partial
        })
    };
    let r = engine::run(t.clone(), ctx()).await;
    stop.store(true, Ordering::SeqCst);
    let partial = watcher.join().expect("a snapshot was inconsistent");
    assert_eq!(r.unwrap(), Outcome::Completed);
    assert!(partial >= 3, "only {partial} snapshots in the middle");
    assert_eq!(
        sha(&std::fs::read(dir.path().join("live.bin")).unwrap()),
        sha(&data)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn many_connections_survive_repeated_pause_and_resume() {
    let data = server::test_data(20 * MIB + 99);
    let total = data.len() as u64;
    let want = sha(&data);
    let s = server::start(data, true, MIB as u64).await;
    let dir = tempfile::tempdir().unwrap();
    let mut t = task(s.url("p.bin"), dir.path(), 12);
    uneven_plan(&t, "p.bin", total, 12);
    let mut before = 0;
    for _ in 0..3 {
        let c = ctx();
        let cancel = c.cancel.clone();
        let job = tokio::spawn(engine::run(t.clone(), c));
        tokio::time::sleep(Duration::from_millis(350)).await;
        cancel.cancel();
        assert_eq!(job.await.unwrap().unwrap(), Outcome::Cancelled);
        // Saved and loaded again, as across a restart of the app.
        let json = serde_json::to_string(&*t.lock().unwrap()).unwrap();
        let loaded: Task = serde_json::from_str(&json).unwrap();
        check_tiling(&loaded.segments, total);
        let now = loaded.downloaded();
        assert!(now > before && now < total, "{before} -> {now} of {total}");
        before = now;
        t = Arc::new(Mutex::new(loaded));
    }
    let sent = s.bytes_sent.load(Ordering::SeqCst);
    assert_eq!(
        engine::run(t.clone(), ctx()).await.unwrap(),
        Outcome::Completed
    );
    let resent = s.bytes_sent.load(Ordering::SeqCst) - sent;
    // The server writes ahead into socket buffers, so leave room; a restart would resend it all.
    assert!(resent < total - before / 2, "resent {resent} of {total}");
    let got = std::fs::read(dir.path().join("p.bin")).unwrap();
    assert_eq!(sha(&got), want);
    check_tiling(&t.lock().unwrap().segments, total);
}

/// Runs a download from the saved `segments` with a .part of `part_len` junk bytes and returns
/// the number of bytes the server sent.
async fn resume_from(segments: Vec<Seg>, part_len: usize) -> u64 {
    let data = server::test_data(MIB);
    let s = server::start(data.clone(), true, 0).await;
    let dir = tempfile::tempdir().unwrap();
    let t = task(s.url("saved.bin"), dir.path(), 2);
    {
        let mut g = t.lock().unwrap();
        g.file_name = "saved.bin".into();
        g.total = Some(MIB as u64);
        g.etag = Some("\"v1\"".into());
        g.segments = segments.clone();
        std::fs::write(g.part_path(), vec![0x5a; part_len]).unwrap();
    }
    let r = engine::run(t.clone(), ctx()).await;
    assert_eq!(r, Ok(Outcome::Completed), "{segments:?}");
    let got = std::fs::read(dir.path().join("saved.bin")).unwrap();
    assert!(got == data, "{segments:?} with {part_len} bytes: corrupt");
    check_tiling(&t.lock().unwrap().segments, MIB as u64);
    s.bytes_sent.load(Ordering::SeqCst)
}

#[tokio::test]
async fn a_part_file_shorter_than_the_saved_progress_restarts() {
    let m = MIB as u64;
    for len in [0, 1000, MIB / 2 - 1] {
        let sent = resume_from(vec![seg(0, m / 2, m / 2), seg(m / 2, m / 2, m)], len).await;
        assert!(sent >= m, "sent {sent}");
    }
}

#[tokio::test]
async fn saved_segments_that_do_not_tile_the_file_restart() {
    let m = MIB as u64;
    for segments in [
        // Overlap.
        vec![seg(0, 700_000, 700_000), seg(500_000, 500_000, m)],
        vec![seg(0, 10, m), seg(0, 10, m)],
        // Gap, missing tail, past the end.
        vec![seg(0, 400_000, 400_000), seg(500_000, 500_000, m)],
        vec![seg(0, 400_000, 500_000)],
        vec![seg(0, 100, m + 1)],
        // `pos` outside the segment.
        vec![seg(0, 600_000, 500_000), seg(500_000, 500_000, m)],
        vec![seg(0, 500_000, 500_000), seg(500_000, 400_000, m)],
    ] {
        let sent = resume_from(segments, MIB).await;
        assert!(sent >= m, "sent {sent}");
    }
}

#[tokio::test]
async fn a_multi_segment_plan_is_not_used_without_range_support() {
    // The first run planned segments and then failed at byte 0; now the server ignores Range.
    let data = server::test_data(MIB);
    let s = server::start(data.clone(), false, 0).await;
    let dir = tempfile::tempdir().unwrap();
    let t = task(s.url("plan.bin"), dir.path(), 4);
    {
        let mut g = t.lock().unwrap();
        g.file_name = "plan.bin".into();
        g.total = Some(MIB as u64);
        g.segments = engine::plan_segments(MIB as u64, 4);
        assert!(g.segments.len() > 1);
        std::fs::write(g.part_path(), b"").unwrap();
    }
    assert_eq!(engine::run(t, ctx()).await.unwrap(), Outcome::Completed);
    assert!(std::fs::read(dir.path().join("plan.bin")).unwrap() == data);
}

#[tokio::test]
async fn an_unused_plan_for_another_size_is_replaced() {
    let data = server::test_data(2000);
    let s = server::start(data.clone(), true, 0).await;
    let dir = tempfile::tempdir().unwrap();
    let t = task(s.url("grown.bin"), dir.path(), 2);
    {
        let mut g = t.lock().unwrap();
        g.file_name = "grown.bin".into();
        g.total = Some(1000);
        g.segments = vec![Seg::new(0, 1000)];
        std::fs::write(g.part_path(), b"").unwrap();
    }
    assert_eq!(engine::run(t, ctx()).await.unwrap(), Outcome::Completed);
    assert!(std::fs::read(dir.path().join("grown.bin")).unwrap() == data);
}

/// A paused entry as 0.9.0 wrote it to downloads.json.
fn saved_by_0_9_0(url: &str, dir: &Path, total: &str, segments: &str) -> Arc<Mutex<Task>> {
    let json = format!(
        r#"{{"id":7,"url":"{url}","kind":"Auto","dir":{dir},"file_name":"old.bin","total":{total},
        "etag":null,"last_modified":null,"resumable":true,"segments":{segments},"status":"Paused",
        "connections":4,"speed_limit":0,"checksum":null,"priority":0,"category":"Other",
        "added":1765000000,"error":null,"referer":null,"suggested_name":null,"checksum_urls":[],
        "header_checksums":[],"verification":null,"verify_retried":false,"had_cookie":false,
        "log":["Download started"],"headers":[],"user_agent":null,"mirrors":[],
        "conflict":"rename","module":null}}"#,
        dir = serde_json::to_string(dir).unwrap()
    );
    let mut t: Task = serde_json::from_str(&json).unwrap();
    t.status = Status::Downloading;
    Arc::new(Mutex::new(t))
}

#[tokio::test]
async fn a_download_paused_by_0_9_0_resumes() {
    let data = server::test_data(2 * MIB);
    let s = server::start(data.clone(), true, 0).await;
    let dir = tempfile::tempdir().unwrap();
    // Out of order, as work stealing leaves them, in a .part preallocated to the full size.
    let t = saved_by_0_9_0(
        &s.url("old.bin"),
        dir.path(),
        "2097152",
        r#"[{"start":0,"pos":1000000,"end":1048576},{"start":1500000,"pos":1700000,"end":2097152},
            {"start":1048576,"pos":1500000,"end":1500000}]"#,
    );
    let mut part = vec![0; data.len()];
    for r in [0..1_000_000, 1_500_000..1_700_000, 1_048_576..1_500_000] {
        part[r.clone()].copy_from_slice(&data[r]);
    }
    std::fs::write(dir.path().join("old.bin.part"), part).unwrap();
    assert_eq!(engine::run(t, ctx()).await.unwrap(), Outcome::Completed);
    assert!(std::fs::read(dir.path().join("old.bin")).unwrap() == data);
    let sent = s.bytes_sent.load(Ordering::SeqCst);
    assert!(sent < MIB as u64, "progress was thrown away: {sent} sent");
}

#[tokio::test]
async fn an_unknown_size_download_paused_by_0_9_0_restarts_cleanly() {
    let data = server::test_data(MIB);
    // Still without ranges, and then with a server that has learned them since.
    for range in [false, true] {
        for pos in [0, 5000] {
            let s = server::start(data.clone(), range, 0).await;
            let dir = tempfile::tempdir().unwrap();
            let t = saved_by_0_9_0(
                &s.url("old.bin"),
                dir.path(),
                "null",
                &format!(r#"[{{"start":0,"pos":{pos},"end":18446744073709551615}}]"#),
            );
            std::fs::write(dir.path().join("old.bin.part"), vec![1; pos]).unwrap();
            let r = engine::run(t.clone(), ctx()).await;
            assert_eq!(r, Ok(Outcome::Completed), "range {range}, pos {pos}");
            assert!(std::fs::read(dir.path().join("old.bin")).unwrap() == data);
            check_tiling(&t.lock().unwrap().segments, MIB as u64);
        }
    }
}

/// A server that sends no length at all: the body ends when the connection closes.
async fn unsized_server(data: Vec<u8>) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/stream.bin", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = l.accept().await {
            let data = data.clone();
            tokio::spawn(async move {
                let _ = sock.read(&mut [0u8; 4096]).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                    .await;
                let _ = sock.write_all(&data).await;
            });
        }
    });
    url
}

#[tokio::test]
async fn an_unknown_size_download_completes() {
    let data = server::test_data(MIB + 5);
    let dir = tempfile::tempdir().unwrap();
    let t = task(unsized_server(data.clone()).await, dir.path(), 8);
    assert_eq!(
        engine::run(t.clone(), ctx()).await.unwrap(),
        Outcome::Completed
    );
    assert!(std::fs::read(dir.path().join("stream.bin")).unwrap() == data);
    let t = t.lock().unwrap();
    assert_eq!(t.total, Some(data.len() as u64));
    check_tiling(&t.segments, data.len() as u64);
}

#[tokio::test]
async fn raising_or_removing_a_limit_wakes_waiting_connections() {
    let data = server::test_data(2 * MIB);
    let s = server::start(data.clone(), true, 0).await;
    for (global, rate) in [(true, 0), (false, 0), (false, 100 * MIB as u64)] {
        let dir = tempfile::tempdir().unwrap();
        let t = task(s.url("slow.bin"), dir.path(), 4);
        let c = ctx();
        let limiter = if global { &c.global } else { &c.local }.clone();
        limiter.set_rate(1);
        let job = tokio::spawn(engine::run(t.clone(), c));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(!job.is_finished(), "the limit had no effect");
        limiter.set_rate(rate);
        let started = Instant::now();
        let r = tokio::time::timeout(Duration::from_secs(10), job)
            .await
            .unwrap_or_else(|_| panic!("global {global}, rate {rate}: still asleep"));
        assert_eq!(r.unwrap().unwrap(), Outcome::Completed);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(std::fs::read(dir.path().join("slow.bin")).unwrap() == data);
    }
}

#[tokio::test]
async fn a_waiting_connection_can_be_cancelled() {
    let s = server::start(server::test_data(MIB), true, 0).await;
    let dir = tempfile::tempdir().unwrap();
    let c = ctx();
    c.local.set_rate(1);
    let cancel = c.cancel.clone();
    let job = tokio::spawn(engine::run(task(s.url("c.bin"), dir.path(), 4), c));
    tokio::time::sleep(Duration::from_millis(300)).await;
    cancel.cancel();
    let r = tokio::time::timeout(Duration::from_secs(2), job).await;
    assert_eq!(r.unwrap().unwrap().unwrap(), Outcome::Cancelled);
}

#[cfg(windows)]
fn is_sparse(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::metadata(p).unwrap().file_attributes() & 0x200 != 0
}

/// Windows needs the sparse flag; elsewhere `set_len` leaves a hole by itself.
fn sparse_file(p: &Path, len: u64) {
    let f = std::fs::File::create(p).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn DeviceIoControl(
                device: *mut std::ffi::c_void,
                code: u32,
                input: *const std::ffi::c_void,
                input_len: u32,
                output: *mut std::ffi::c_void,
                output_len: u32,
                returned: *mut u32,
                overlapped: *mut std::ffi::c_void,
            ) -> i32;
        }
        let (null, mut n) = (std::ptr::null_mut(), 0u32);
        // SAFETY: the handle is open for the call; FSCTL_SET_SPARSE accepts a null input.
        let ok =
            unsafe { DeviceIoControl(f.as_raw_handle(), 0x900C4, null, 0, null, 0, &mut n, null) };
        assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    }
    f.set_len(len).unwrap();
}

#[tokio::test]
async fn a_sparse_part_file_does_not_count_as_reserved_space() {
    let dir = tempfile::tempdir().unwrap();
    // More than the disk can take, however much of the .part seems to be there already.
    let free = dlcore::util::free_space(dir.path()).unwrap();
    let total = free + (64 << 30);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/huge.bin", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = l.accept().await {
            let mut b = [0u8; 4096];
            let n = sock.read(&mut b).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&b[..n]).to_ascii_lowercase();
            if !req.contains("range: bytes=0-0\r") {
                continue; // a data request: the precheck let it through
            }
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Range: bytes 0-0/{total}\r\nConnection: close\r\n\r\nx"
            );
            let _ = sock.write_all(head.as_bytes()).await;
        }
    });
    let t = task(url, dir.path(), 2);
    let part = {
        let mut g = t.lock().unwrap();
        g.file_name = "huge.bin".into();
        g.total = Some(total);
        g.segments = vec![seg(0, 4096, total)];
        g.part_path()
    };
    sparse_file(&part, total);
    let mut c = ctx();
    c.retries = 0;
    let e = engine::run(t.clone(), c).await.unwrap_err();
    assert!(e.starts_with("not enough disk space: need"), "{e}");
    assert_eq!(t.lock().unwrap().downloaded(), 4096, "progress is kept");
    assert!(part.exists());
}

#[cfg(windows)]
#[tokio::test]
async fn only_the_unfinished_file_of_several_connections_is_sparse() {
    let data = server::test_data(4 * MIB);
    let s = server::start(data.clone(), true, MIB as u64).await;
    for (conns, sparse) in [(4, true), (1, false)] {
        let dir = tempfile::tempdir().unwrap();
        let t = task(s.url("a.iso"), dir.path(), conns);
        let c = ctx();
        let cancel = c.cancel.clone();
        let job = tokio::spawn(engine::run(t.clone(), c));
        tokio::time::sleep(Duration::from_millis(300)).await;
        cancel.cancel();
        assert_eq!(job.await.unwrap().unwrap(), Outcome::Cancelled);
        assert_eq!(is_sparse(&dir.path().join("a.iso.part")), sparse);
        assert_eq!(engine::run(t, ctx()).await.unwrap(), Outcome::Completed);
        // Windows refuses to mount a sparse ISO or VHD, so the flag must not outlive the .part.
        let path = dir.path().join("a.iso");
        assert!(!is_sparse(&path));
        assert!(std::fs::read(&path).unwrap() == data);
    }
}

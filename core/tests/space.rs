//! The disk-space check against other downloads that are still running: a sparse .part reserves
//! nothing, so what they have left to write has to be counted.
use dlcore::{Ctx, Outcome, RateLimiter, Settings, Status, Task, engine, util};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// The check looks at every transfer of the process, so these tests must not overlap.
static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn ctx() -> Ctx {
    Ctx {
        protocol_client: Settings::default().build_protocol_client().unwrap(),
        client: Settings::default().build_client().unwrap(),
        global: Arc::new(RateLimiter::new(0)),
        local: Arc::new(RateLimiter::new(0)),
        retries: 0,
        cancel: CancellationToken::new(),
        verify: false,
    }
}

/// `percent` of the free space of the volume the tests run on.
fn share(dir: &Path, percent: u64) -> u64 {
    util::free_space(dir).unwrap() / 100 * percent
}

/// Serves files whose size is their name (`/<size>/x.bin`) and then sends no data: the connection
/// stays open, or is closed at once for a name starting with `fail`.
async fn server() -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut b = [0u8; 4096];
                let n = sock.read(&mut b).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&b[..n]).to_ascii_lowercase();
                let total = req.split('/').nth(1).unwrap_or("").to_string();
                let range = req.split("range: bytes=").nth(1).unwrap_or("");
                let range = range.split('\r').next().unwrap_or("");
                let (a, z) = range.split_once('-').unwrap_or(("0", "0"));
                let len = z.parse::<u64>().unwrap() - a.parse::<u64>().unwrap() + 1;
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {len}\r\nContent-Range: bytes {a}-{z}/{total}\r\nConnection: close\r\n\r\n"
                );
                let _ = sock.write_all(head.as_bytes()).await;
                if range == "0-0" {
                    let _ = sock.write_all(b"x").await;
                } else if !req.contains("/fail") {
                    let _ = sock.read(&mut b).await; // until the client hangs up
                }
            });
        }
    });
    base
}

struct Download {
    task: Arc<Mutex<Task>>,
    part: PathBuf,
    cancel: CancellationToken,
    job: JoinHandle<Result<Outcome, String>>,
}

impl Download {
    fn start(task: Arc<Mutex<Task>>, part: PathBuf) -> Download {
        let c = ctx();
        Download {
            cancel: c.cancel.clone(),
            job: tokio::spawn(engine::run(task.clone(), c)),
            task,
            part,
        }
    }

    fn new(base: &str, dir: &Path, name: &str, total: u64, connections: u32) -> Download {
        let task = Task {
            url: format!("{base}/{total}/{name}"),
            dir: dir.into(),
            connections,
            status: Status::Downloading,
            ..Default::default()
        };
        Self::start(Arc::new(Mutex::new(task)), dir.join(format!("{name}.part")))
    }

    /// True once the transfer runs, false when the check refused it.
    async fn admitted(&mut self) -> bool {
        for _ in 0..1000 {
            if self.job.is_finished() {
                let e = (&mut self.job).await.unwrap().unwrap_err();
                assert!(e.starts_with("not enough disk space: need"), "{e}");
                assert_eq!(util::error_code(&e), "disk");
                return false;
            }
            if std::fs::metadata(&self.part).is_ok_and(|m| m.len() > 0) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{} neither started nor failed", self.part.display());
    }

    async fn pause(self) -> Arc<Mutex<Task>> {
        self.cancel.cancel();
        assert_eq!(self.job.await.unwrap().unwrap(), Outcome::Cancelled);
        self.task
    }
}

#[tokio::test]
async fn a_running_download_keeps_the_space_it_still_needs() {
    let _alone = ALONE.lock().await;
    let base = server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = share(dir.path(), 60);
    let mut first = Download::new(&base, dir.path(), "a.bin", size, 4);
    assert!(first.admitted().await);
    let mut second = Download::new(&base, dir.path(), "b.bin", size, 4);
    assert!(!second.admitted().await, "both would run into a full disk");
    assert!(!second.part.exists());
    // A smaller one fits beside the first.
    let mut small = Download::new(&base, dir.path(), "c.bin", share(dir.path(), 10), 4);
    assert!(small.admitted().await);
    small.pause().await;

    // Pausing gives the space back, and a resumed download does not count itself.
    let mut task = first.pause().await;
    for _ in 0..2 {
        let mut again = Download::start(task, dir.path().join("a.bin.part"));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(again.admitted().await, "counted itself");
        task = again.pause().await;
    }
    std::fs::remove_file(dir.path().join("a.bin.part")).unwrap();
    let mut second = Download::new(&base, dir.path(), "b.bin", size, 4);
    assert!(second.admitted().await, "not released by the pause");
    second.pause().await;
}

#[tokio::test]
async fn failed_and_dropped_downloads_release_their_space() {
    let _alone = ALONE.lock().await;
    let base = server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = share(dir.path(), 60);
    let failed = Download::new(&base, dir.path(), "fail.bin", size, 4);
    let e = failed.job.await.unwrap().unwrap_err();
    assert!(!e.starts_with("not enough disk space:"), "{e}");
    let mut dropped = Download::new(&base, dir.path(), "a.bin", size, 4);
    assert!(dropped.admitted().await, "not released by the failure");
    dropped.job.abort();
    assert!((&mut dropped.job).await.unwrap_err().is_cancelled());
    let mut last = Download::new(&base, dir.path(), "b.bin", size, 4);
    assert!(last.admitted().await, "not released by the abort");
    last.pause().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_two_downloads_starting_together_only_one_passes() {
    let _alone = ALONE.lock().await;
    let base = server().await;
    for round in 0..10 {
        let dir = tempfile::tempdir().unwrap();
        let size = share(dir.path(), 60);
        let mut a = Download::new(&base, dir.path(), "a.bin", size, 4);
        let mut b = Download::new(&base, dir.path(), "b.bin", size, 4);
        let (pa, pb) = tokio::join!(a.admitted(), b.admitted());
        assert!(pa != pb, "round {round}: {pa} and {pb}");
        if pa { a } else { b }.pause().await;
    }
}

#[tokio::test]
async fn space_that_really_is_reserved_is_not_counted_twice() {
    let _alone = ALONE.lock().await;
    let base = server().await;
    let dir = tempfile::tempdir().unwrap();
    // One connection: on Windows the .part takes its full size from the volume at once.
    let (size, other) = (share(dir.path(), 20), share(dir.path(), 70));
    let mut first = Download::new(&base, dir.path(), "a.bin", size, 1);
    assert!(first.admitted().await);
    let mut second = Download::new(&base, dir.path(), "b.bin", other, 4);
    assert!(second.admitted().await, "refused although it fits");
    second.pause().await;
    first.pause().await;
}

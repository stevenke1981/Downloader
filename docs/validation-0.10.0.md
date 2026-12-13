# Downloader 0.10.0 validation — 2026-12-13

Base: `b9f42f9` (0.9.0 plus the unreleased reference-alignment work, see [validation-0.9.0.md](validation-0.9.0.md)). Scope: the fixes the C++ port (downloader-cpp v0.12.x) gained after 0.9: YouTube InnerTube clients without proof-of-origin tokens, task paths kept inside the download folder, torrent layout checks, raw UTF-8 `Content-Disposition` names, `dlxctl register-browser` / `unregister-browser`, and the IPC request timeout.

## Evidence (Windows 11, local, and GitHub Actions)

| Check | Result | Evidence |
| --- | --- | --- |
| Format | PASS | `cargo fmt --all --check` |
| Strict Clippy | PASS | `cargo clippy --profile ci -p downloader-core --all-targets --locked -- -D warnings` (GNU); workspace clippy with `+stable-x86_64-pc-windows-msvc`; CI on Linux, macOS and Windows |
| Core tests | PASS | `cargo test --profile ci --locked -p downloader-core` on the merged branch: core unit 202 passed, all integration suites passed, 0 failed |
| YouTube clients | PASS | `sites::youtube::tests`: VISIONOS, IOS_PRODUCER, ANDROID_VR in order, with each client's context and User-Agent |
| YouTube split without itag 18 | PASS | `media::site::tests`: split pair muxed when no progressive stream is offered; a task with an old saved User-Agent uses the resolving client's |
| Live YouTube download | PASS | `dlx` (ci profile): `jNQXAC9IVRw` (19 s) and `dQw4w9WgXcQ` (3:33, 1920x1080 H.264 + AAC, 84.4 MB) complete; ffprobe and an ffmpeg decode report no errors |
| Task paths | PASS | `manager::tests::loaded_tasks_stay_inside_the_download_folder` (`../`, `..\`, `C:\`, `/etc/`, `sub/../../`), `add_with_an_empty_folder_uses_the_download_folder`, `referer_with_line_breaks_is_refused` |
| Torrent layout | PASS | `torrent::tests`: piece length 0, length overflow, too many / too few / partial hashes, no data and too many blocks fail with `invalid torrent descriptor`; valid layouts pass librqbit's own `validate()` |
| UTF-8 file names | PASS | `util::disposition` tests and `engine::tests::a_raw_utf8_disposition_names_the_published_file`; `tests/google_drive.rs` non-ASCII HTML attachment |
| dlxctl browser commands | PASS | `tests/cli/browser.rs`: help, schema, missing host fails before writing; full register/unregister round trip on Linux and macOS CI with a temporary HOME |
| Unicode CLI arguments | PASS | `tests/cli/unicode.rs`: Unicode output folder, file names and state folder for `dlx` and `dlxctl` |
| IPC idle connection | PASS | `ipc::tests`: a silent connection is closed after 5 s while other clients are served |

## Limits

A magnet link whose peers serve metadata with a piece length of 0 can still close the program: librqbit validates that metadata before Downloader sees it. The browser registration round trip is not run on Windows, where it would write the real HKCU keys; the installer smoke test covers the Windows registration. YouTube can change client restrictions again without notice. The other 0.9.0 limits are unchanged.

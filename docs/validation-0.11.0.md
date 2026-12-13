# Downloader 0.11.0 validation — 2026-12-13

Base: `7af749f` (0.10.0 plus the X changes). Scope: videos of promoted X posts, which sit only in the post's unified card, and the automatic fallback through the post's video variants (MP4 by bitrate, then HLS), with retries of transient failures on the same variant.

## Evidence (Windows 11, local)

| Check | Result | Evidence |
| --- | --- | --- |
| Format | PASS | `cargo fmt --all --check` |
| Strict Clippy | PASS | `cargo clippy --release -p downloader-core --all-targets --locked -- -D warnings` |
| Core tests | PASS | `cargo test --release --locked -p downloader-core`: 363 passed (core unit 217, integration 146), 0 failed |
| Promoted-post card | PASS | `sites::x::tests::pick_finds_the_video_of_a_promoted_posts_unified_card` (trimmed real syndication response): variants 1080p, 720p, 360p, 270p, HLS in that order; `card_media_follow_the_components_order`, `pick_finds_the_card_of_a_quoted_tweet`, `an_invalid_card_means_no_video` |
| URL trust | PASS | `card_rejects_untrusted_hosts_and_schemes`, `pick_rejects_untrusted_hosts_and_schemes`, `trusted_url_rules`: other hosts, `http`, userinfo and non-default ports are refused |
| Variant fallback | PASS | `media::site::tests::x`: a 404 on the top variant downloads the next one; every variant failing reports the last error; a 5xx is retried twice on the same variant before the fallback; a local error (publishing fails) stops without trying another variant |
| Fallback without the fix | FAIL as expected | With the same-variant retry disabled, `x_retries_a_transient_failure_on_the_same_variant` and `x_falls_back_when_a_transient_failure_persists` fail |
| Live X download | PASS | `dlx --video` on `https://x.com/DeemosTech/status/2120192217482690735` (a promoted post that failed with `x: tweet has no video` in 0.10.0): 15,515,214 bytes, ffprobe reports H.264 1920x1080 and AAC |

## Limits

The fallback was exercised only against the local test server; on X the top variant downloaded at once. A connection dropped part-way through a response is covered by the error classification tests only, because the test server cannot drop a connection mid-body. Only the first video of a post with several videos is downloaded. X can change the syndication response at any time. The other 0.10.0 limits are unchanged.

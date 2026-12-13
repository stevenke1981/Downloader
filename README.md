# Downloader

Download-engine dependencies and OS integration boundaries: [Dependencies and modules](docs/dependencies-and-modules.md).

桌面控制：完成項目雙擊定位、Windows 系統匣、浮動精簡視窗。詳見 [繁中使用說明](docs/desktop-controls.zh-TW.md)。

易用性（0.6.0）：搜尋框、右鍵選單、快捷鍵、清除已完成、狀態列按鈕。詳見 [易用性說明](docs/usability.zh-TW.md)。

[![CI](https://github.com/stevenke1981/Downloader/actions/workflows/ci.yml/badge.svg)](https://github.com/stevenke1981/Downloader/actions/workflows/ci.yml)

**[繁體中文](#繁體中文) | [English](#english)**

## Downloads

**[最新版 v0.11.0 / Latest release](https://github.com/stevenke1981/Downloader/releases/tag/v0.11.0)**

| 平台 / Platform | 下載 / Download |
| --- | --- |
| Windows x64 | [安裝版 / Installer](https://github.com/stevenke1981/Downloader/releases/download/v0.11.0/downloader-setup-windows-x64.exe) · [免安裝版 / Portable ZIP](https://github.com/stevenke1981/Downloader/releases/download/v0.11.0/downloader-windows-x64.zip) |
| macOS · Apple silicon / Intel | [Downloader.app ZIP](https://github.com/stevenke1981/Downloader/releases/download/v0.11.0/downloader-macos-universal-app.zip) · [通用版 / Universal tar.gz](https://github.com/stevenke1981/Downloader/releases/download/v0.11.0/downloader-macos-universal.tar.gz) |
| Linux x64 | [Linux tar.gz](https://github.com/stevenke1981/Downloader/releases/download/v0.11.0/downloader-linux-x64.tar.gz) |
| Chrome / Brave / Edge | [瀏覽器擴充功能 / Browser extension ZIP](https://github.com/stevenke1981/Downloader/releases/download/v0.11.0/downloader-browser-extension.zip) |

[SHA-256 校驗值 / Checksums](https://github.com/stevenke1981/Downloader/releases/download/v0.11.0/SHA256SUMS.txt) · [發行歷史 / Release history](https://github.com/stevenke1981/Downloader/releases) · [變更紀錄 / Changelog](CHANGELOG.md)

![screenshot](docs/screenshot.png)

---

## 繁體中文

Downloader 是用 Rust 寫的多連線下載加速／管理工具，介面用 Slint，支援 Windows、Linux、macOS。

**工具**視窗提供低／中／高流量模式、站點與資料夾規則、網頁遞迴擷取／FTP 瀏覽、單次計劃任務，以及遠端 API。新增下載可一次貼上多個網址，也能匯入或拖入 Torrent／Metalink 檔。「自動」模式可辨識 YouTube 單支影片與 X 貼文影片。其他網頁影音請選擇「網頁影音（Rust）」。完整用途對照與驗收範圍見 [FDM 功能對照](docs/fdm-feature-matrix.zh-TW.md) 及 [使用說明](docs/fdm-tools.zh-TW.md)。

### 功能
- **多連線分段下載**：用 HTTP Range 把檔案切成多段同時下載（每個下載最多 32 條連線，可設定）。先下完的連線會自動把最慢那段切一半接手，不會被單一條慢連線拖住。
- **續傳**：暫停或關掉程式後，進度會存起來，下次開啟會接著下載。會檢查 ETag / Last-Modified，伺服器上的檔案變了就從頭下載；伺服器不支援 Range 時自動改用單一連線。
- **下載佇列**：同時下載數上限、優先順序（低／一般／高）、失敗自動重試（指數退避）。
- **限速**：全域限速和每個下載各自的限速（token bucket）。
- **排程**：只在指定時段（例如 02:00–07:00）下載，跨午夜也可以。
- **代理伺服器**：HTTP、HTTPS、SOCKS5。
- **自動驗證完整性**（預設開啟，可在設定關閉）：下載完一定會檢查大小和每一段是否完整；接著在同一個遠端資料夾找校驗檔（`檔名.sha256/.sha512/.b2/.sha1/.md5`、`sha256sums.txt`、`SHA256SUMS`、`b2sums.txt`、`md5sums.txt`、`CHECKSUMS` 等，支援 GNU 和 BSD 格式），也會用伺服器的 `Digest`、`Repr-Digest`、`Content-MD5`、`x-goog-hash` 標頭；ETag 剛好是 MD5 時只當參考。支援 SHA-256、SHA-512、SHA-1、MD5、BLAKE2b-512。比對不符時自動重新下載一次，還是不符就標成「驗證失敗」。清單有「完整性」欄，詳細資料顯示演算法、預期值、實際值和來源。有 `.sig`/`.asc` 時會顯示「有簽章檔」，但目前不驗證 OpenPGP 簽章。也可以在新增下載時貼上雜湊值（依長度判斷演算法，BLAKE2b 請加 `b2:`）。
- **分類**：依副檔名自動分成影片、音樂、壓縮檔、文件、程式、圖片、其他，可選擇存到各分類的子資料夾。
- **介面**：工具列、側邊欄篩選（全部／進行中／已完成／分類）、下載清單（名稱、大小、進度、速度、剩餘時間、狀態）、詳細資料區（每一段的進度圖、連線數、限速、優先順序）。
- **易用性（0.6.0）**：依名稱或網址搜尋、右鍵選單、常用快捷鍵（Ctrl+N／Ctrl+V／Ctrl+F／Space／Delete），以及只清除清單、保留檔案的「清除已完成」。詳見 [易用性說明](docs/usability.zh-TW.md)。
- **剪貼簿監看**（可選）：複製下載連結時自動跳出新增視窗；亦可設為直接自動下載、不跳視窗。
- **多國語言**：繁體中文、簡體中文、English、日本語、한국어、Español、Deutsch、Français，在設定裡切換立即生效。系統語言是中文時預設繁體中文（簡體中文系統預設簡體）。
- **命令列工具 `dlx`**：不需要介面的下載，可續傳。
- **檔案已存在時**：預設另存為 `name (1).ext`；也可以覆蓋（新檔驗證完成後才替換），或直接略過。
- **自訂標頭與 User-Agent**：新增下載時可設定額外的 HTTP 標頭與 User-Agent（不能設定 Cookie、Authorization 等會影響連線的標頭）。
- **佇列匯出／匯入**：未完成的下載可匯出成 JSON 再匯入（不含 Cookie 與密碼）。
- **磁碟空間預檢**：Windows、Linux 與 macOS 可在下載前檢查剩餘空間，檔案系統無法回報容量時會跳過預檢。
- **HTTP 備援網址**：當主網址發生可切換來源的錯誤時，依序嘗試指向同大小檔案的備援網址。使用 `dlx --mirror`、`dlxctl add --mirror` 或 resolver 模組。詳見 [備援網址](docs/cli.md#mirrors)。
- **模組（選用，預設關閉）**：外部小程式可解析連結，或在下載完成／失敗時接手。請在 **工具 > Modules** 啟用，並逐一核准。詳見 [模組說明](docs/modules.md)。

### 瀏覽器擴充功能（Chrome / Brave / Edge）
`extension/` 是 Manifest V3 擴充功能，Chrome、Edge、Brave 都能用：
- 右鍵選單：用 Downloader 下載連結、圖片、影音、此網頁，以及「下載全部連結」。
- 自動攔截瀏覽器下載，交給 Downloader（會帶上網址、來源網頁和檔名）。
- 預設會把該網站的 Cookie 一併交給 Downloader（只經本機連線傳給 App、只存在記憶體、不寫入磁碟），需要登入才能下載的檔案也能接手；可在選項關閉。App 重新啟動後，這類下載的續傳可能需要重新從瀏覽器下載。
- 選項：開關攔截、最小檔案大小、只攔截／不攔截的副檔名、按住 Alt 點擊改用瀏覽器下載、連不上 Downloader 時改用瀏覽器下載。
- 介面支援和 App 相同的 8 種語言。

**從 App 安裝**：開啟 **設定 → 瀏覽器擴充功能**，選擇 Chrome、Brave 或 Edge。頁面提供本機連線元件的檢查／註冊、擴充功能資料夾位置、複製路徑，以及開啟所選瀏覽器擴充功能頁面的按鈕。依畫面引導開啟「開發人員模式」，再用「載入未封裝項目」選取該資料夾。詳見 [瀏覽器整合使用說明](docs/browser-setup.zh-TW.md)。

狀態只表示本機連線元件是否正確指向目前的 App；擴充功能仍需在各瀏覽器使用的個人資料中載入。

**手動安裝方式**（還沒上架 Chrome 線上應用程式商店）：
1. 下載上方的[瀏覽器擴充功能 ZIP](#downloads) 並解壓縮（Windows 安裝版已放在安裝目錄的 `extension` 資料夾）。
2. 打開 `chrome://extensions`（Brave 是 `brave://extensions`、Edge 是 `edge://extensions`），開啟「開發人員模式」。
3. 按「載入未封裝項目」，選擇解壓縮後的資料夾。擴充功能 ID 固定為 `dikofgcelgoincfekonbdlmodjehgaah`。
4. 註冊連線元件：Windows 安裝程式會自動做（可在安裝時取消勾選）；免安裝版、macOS、Linux 請執行一次 `downloader --register-browser`。移除用 `downloader --unregister-browser`，解除安裝時會自動移除。

運作方式：擴充功能透過 Native Messaging 呼叫 `downloader-host`，它再經由 127.0.0.1 的本機連線（附隨機 token）把下載交給執行中的 Downloader；App 沒開的話會自動啟動。

### 安裝與平台需求
- Windows 提供繁中／英文安裝版和免安裝版。安裝程式未簽署數位簽章，第一次執行可能出現 SmartScreen 警告。
- macOS 的 `Downloader.app` 支援 Apple 晶片和 Intel，未經 Apple 公證。
- Linux 的資料夾選擇視窗需要 GTK 3。

### 命令列 `dlx`
```
dlx https://example.com/file.iso -o ~/Downloads -c 16 --limit 5M --checksum <sha256>
```
按 Ctrl+C 中斷後，再執行同一個指令就會續傳。

### 給 AI 代理與腳本
`dlx --json` 與 `dlxctl --json` 輸出機器可讀的結果，退出碼 0–7 與 130 有固定意義。`dlxctl help --json`、`dlx --schema` 與 `dlxctl doctor --json` 可讓代理自行探索與診斷。開發與腳本指引請見 [AGENTS.md](AGENTS.md)、[命令列參考](docs/cli.md) 與 [模組](docs/modules.md)。

### Google Drive
公開的單一檔案分享連結可直接加入 Downloader，會解析下載確認頁並使用伺服器回傳的檔名。需要登入的檔案請先在瀏覽器登入，再從 Drive 按「下載」；擴充功能會保留已解析的檔案網址與該網址的 Cookie。Google 登入頁不會被當成檔案儲存。

資料夾連結請在瀏覽器開啟後選取檔案下載；Downloader 不會遞迴列出資料夾。瀏覽器自行產生的 `blob:` ZIP 由瀏覽器下載。更新本機擴充功能檔案後，請在瀏覽器的擴充功能頁按「重新載入」。

### 內建 Rust 通訊協定
**YouTube 與 X（0.9.0）**：Downloader 會將單支 YouTube 影片的 H.264（最高 1080p）與 AAC 合併成 MP4。0.10.0 起改用不需 proof-of-origin token 的 VISIONOS、IOS_PRODUCER、ANDROID_VR 用戶端，修正只下載到第一分鐘的 `http 403` 問題。使用 `dlx --audio` 或「音訊轉 MP3（YouTube）」下載 MP3。X（Twitter）貼文支援 MP4 和 HLS；0.11.0 起也能下載廣告（promoted）貼文的影片，最高畫質下載失敗時會自動改抓較低解析度，最後才用 HLS。下載清單會在取得影片或貼文標題後更新，並保留你指定的檔名。頻道、播放清單與個人頁不支援。詳見 [CLI 範例](docs/cli.md#youtube-and-x)。

FTP／目錄瀏覽、Metalink、BitTorrent／磁力連結、HLS、RTSP H.264／G.711 與 MMS-over-HTTP 均在程式內執行，不需要安裝 aria2、FFmpeg、yt-dlp 或 curl。`dlx --tools` 與工具視窗列出內建引擎。

`.m3u8` 可直接加入；一般網頁請選擇「網頁影音（Rust）」或使用 `dlx --video`。擷取支援網頁直接提供的媒體與 HLS，不解密 DRM 或執行網站的簽章 JavaScript。RTSP 輸出 H.264 Annex B 或獨立 G.711 音軌的 PCM16 WAV，不進行音訊／影片混流；MMS 支援 HTTP transport，未實作舊 MMST transport。詳細支援範圍、續傳與測試請見 [原生引擎說明](docs/fdm-tools.zh-TW.md) 與 [功能對照](docs/fdm-feature-matrix.zh-TW.md)。

「預覽」會開啟內建圖片／文字視窗；其他支援媒體與文件顯示檔案資訊，尚無影音播放或 PDF／EPUB 排版。開啟資料夾與使用者明確新增的排程程式仍是系統整合功能。

### 平台限制
- **系統匣圖示**：目前只有 Windows；其他平台可用精簡視窗。

### 建置
```
cargo build --release --locked
cargo test --release --locked --workspace
```
翻譯檔在 `gui/lang/`，由 `scripts/gen_po.py` 產生。

Windows 本機完整檢查（不使用 GitHub Actions）：`powershell -File scripts/verify-local.ps1`。包含格式、Clippy、release 建置／測試、擴充功能 Node 回歸測試與 CLI 啟動；加 `-BuildInstaller` 可一併建置 Windows 安裝程式，需要已安裝 Inno Setup。

---

## English

Downloader is a multi-connection download accelerator and manager written in Rust with a Slint GUI, for Windows, Linux and macOS.

The **Tools** window includes traffic presets, site and folder rules, bounded web crawling, FTP listing, one-shot scheduled actions, and an opt-in authenticated remote API. Paste multiple URLs or import or drop Torrent and Metalink descriptors. Automatic mode recognizes individual YouTube videos and X post videos. For other webpage media, select **Webpage media (Rust)**. See the [FDM feature matrix](docs/fdm-feature-matrix.zh-TW.md) for the supported workflows.

Get the installer, portable builds and checksums from [Downloads](#downloads). The Windows installer is unsigned, the macOS app is not notarized, and the Linux folder picker requires GTK 3.

### Features
- **Segmented multi-connection downloads** over HTTP/HTTPS using Range requests (up to 32 connections per download). Connections that finish early split the largest remaining segment, so one slow connection never holds up the download.
- **Resume across restarts**: segment state is persisted; ETag / Last-Modified are checked and the download restarts if the file changed. Servers without Range support fall back to a single connection.
- **Queue** with a max-concurrent limit, priorities, and retries with exponential backoff.
- **Speed limits**: global and per download (token bucket).
- **Scheduler**: only download inside a time window (e.g. 02:00–07:00, wraps midnight).
- **Proxy**: HTTP, HTTPS and SOCKS5.
- **Automatic integrity verification** (on by default): size and segment completeness are always checked; then checksum sidecars (`<file>.sha256/.sha512/.b2/.sha1/.md5`) and lists (`sha256sums.txt`, `SHA256SUMS`, `b2sums.txt`, `md5sums.txt`, `CHECKSUMS`, ...; GNU and BSD formats) in the same remote directory, checksum links the browser extension saw on the page, and `Digest` / `Repr-Digest` / `Content-MD5` / `x-goog-hash` headers are used (an MD5-looking ETag is advisory only). SHA-256, SHA-512, SHA-1, MD5 and BLAKE2b-512. A mismatch triggers one full re-download, then the download is marked "Verification failed". `.sig`/`.asc` signatures are detected and reported but not verified. `dlx --verify auto|off|<hash>`.
- **Categories** by file type (video, music, archives, documents, programs, images, other) with optional per-category sub-folders.
- **GUI**: toolbar, sidebar filters, download list (name, size, progress, speed, ETA, status), details pane with a per-segment progress map, add-download and settings dialogs.
- **Clipboard watching** (optional) opens the add dialog when you copy a link, or starts the download right away when auto-download is on.
- **8 languages** switchable at runtime: 繁體中文, 简体中文, English, 日本語, 한국어, Español, Deutsch, Français. Traditional Chinese is the default on Chinese systems (Simplified on zh-CN/zh-SG).
- **`dlx` CLI** for headless, resumable downloads.
- **Usability (0.6.0)**: search by name or URL, right-click menu, common shortcuts, and "Clear completed" that removes list entries but keeps files. Guide (in Traditional Chinese): [usability guide](docs/usability.zh-TW.md).
- **Modules** (optional, off by default): external programs can resolve links or act when a download completes or fails. Enable them in **Tools > Modules** and approve each one. See [modules](docs/modules.md).
- **File exists**: save as `name (1).ext` (default), overwrite (only after the new file verifies), or skip.
- **Custom headers and User-Agent** per download, **queue export/import** as JSON (no cookies or passwords), and **duplicate detection** via `dlxctl add --unique` and the remote API.
- **Disk-space precheck** on Windows, Linux and macOS when the filesystem reports free space.
- **Mirrors (0.8.0)**: give a download alternative `http(s)` links (`dlx --mirror`, `dlxctl add --mirror`, or a resolver module); they are tried in order when the main link fails, only for a file of the same size. See [Mirrors](docs/cli.md#mirrors).

### Browser extension (Chrome / Brave / Edge)
`extension/` is a Manifest V3 extension for Chrome, Edge and Brave: context-menu items for links, images, video/audio, the page and "download all links"; automatic interception of browser downloads (the site's cookies are forwarded to the app by default so downloads that need a login work — sent only over the local connection, kept in memory, never written to disk; can be turned off); options for enabling interception, minimum size, include/exclude file types, Alt+click bypass and falling back to the browser when the app can't be reached. Localized in the same 8 languages.

**Install from the app**: open **Settings → Browser extension**, select Chrome, Brave or Edge, register/repair the native connector, then use the folder/path and browser-page buttons. Enable Developer mode in that browser, click **Load unpacked**, and select the displayed extension folder. Connector readiness checks the current installation's native host; it does not claim the extension is loaded in a browser profile.

**Manual install** (not on the Chrome Web Store): unzip `downloader-browser-extension.zip` from the release (the Windows installer also puts it in `<install dir>\extension`), open `chrome://extensions`, `brave://extensions` or `edge://extensions`, enable Developer mode, click "Load unpacked" and choose the folder. The extension ID is fixed: `dikofgcelgoincfekonbdlmodjehgaah`. The Windows installer registers the native messaging host; otherwise run `downloader --register-browser` once (`--unregister-browser` removes it).

On Windows, run `powershell -File scripts/verify-local.ps1` for local format/lint/release build/tests, extension regressions and CLI checks without GitHub Actions. Add `-BuildInstaller` if Inno Setup is installed.

How it works: the extension talks to `downloader-host` via native messaging; the host forwards to the running app over a token-protected 127.0.0.1 connection and starts the app if needed.

### Google Drive
Public single-file share links resolve their download confirmation page and use the response filename. For files requiring sign-in, log in and start the download in the browser; the extension keeps a resolved media URL and the cookies matching that URL. Google sign-in pages are never saved as files.

Open folder links in the browser and select files to download; recursive folder listing is not supported. Browser-generated `blob:` ZIPs stay with the browser. Reload the extension in the browser after updating its local files.

### Built-in Rust protocols
**YouTube and X (0.9.0)**: Downloader muxes H.264 (up to 1080p) and AAC from a single YouTube video into an MP4. It tries a 360p muxed stream if YouTube limits the HD streams. Use `dlx --audio` or **Audio as MP3 (YouTube)** to save an MP3. X (Twitter) post videos support MP4 and HLS. From 0.11.0, videos of promoted posts download too, and a failed resolution falls back to the next lower one and finally to HLS. The download list updates when the video or post title is available and keeps any filename you entered. Channels, playlists and profiles are unsupported. See the [CLI examples](docs/cli.md#youtube-and-x).

FTP/listing, Metalink, BitTorrent/magnet, HLS, RTSP H.264/G.711 and MMS-over-HTTP run in process using Rust libraries. No aria2, FFmpeg, yt-dlp or curl installation is required. `dlx --tools` lists embedded engines. Add `.m3u8` directly; use `--video` for direct media/HLS exposed by a webpage. DRM and JavaScript signature deciphering are unsupported. RTSP writes H.264 Annex B or audio-only G.711 decoded to PCM16 WAV, without audio/video remuxing; legacy MMST is unsupported. See the [engine guide](docs/fdm-tools.zh-TW.md) for protocol limits.

Preview displays images/text inside Downloader and metadata for other supported media/documents; audio/video playback and PDF/EPUB rendering are not implemented. Open folder and explicitly configured scheduled programs remain OS integration features. The system tray icon remains Windows-only.

### For AI agents and scripts / 給 AI 代理與腳本
`dlx --json` and `dlxctl --json` print machine-readable results, and exit codes 0–7 and 130 have fixed meanings. Agents can discover the tools with `dlxctl help --json` and `dlx --schema`, and diagnose with `dlxctl doctor --json`. See [AGENTS.md](AGENTS.md), the [CLI reference](docs/cli.md) and [modules](docs/modules.md).

### License
MIT. This is an independent project; it is not affiliated with Free Download Manager, and all icons are original.

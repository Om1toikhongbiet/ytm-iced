# Development Log — `ytm-iced`

Ghi chú từng bước xây dựng `ytm-iced` (Native Rust GUI YouTube Music client với `iced 0.14` + `rustypipe 0.11`).

---

## Step 1 — Khởi tạo MVP (`2026-11-28`)

### Đã làm
1. **Khởi tạo Cargo project (`edition = "2024"`):**
   - Dùng `iced 0.14` (`tokio`, `image`, `advanced`) cho GUI native Wayland.
   - Dùng `rustypipe 0.11` với `default-features = false, features = ["rustls-tls-webpki-roots"]` và `reqwest` dùng `rustls-tls` để compile thuần Rust không phụ thuộc `pkg-config` / `openssl-sys`.
2. **YouTube Music backend (`src/ytm.rs`):**
   - Tải danh sách nhạc mới / bảng xếp hạng (`load_home`), tìm kiếm bài hát (`search_tracks`), lấy lyrics và gợi ý tiếp theo (`fetch_extras`).
   - Giải mã link stream audio/video (`resolve_stream`): ưu tiên `yt-dlp` nếu có trên máy (có hỗ trợ `~/.config/ytm-iced/cookies.txt`), tự fallback sang `rustypipe` (`Ios`, `Android`, `DesktopMusic`).
   - Tích hợp `download_track` lưu về `~/Music/YTM/` (dùng `yt-dlp` hoặc tải trực tiếp + `ffmpeg` chuyển `.m4a`).
   - Tích hợp `extract_accent_color` trích màu nổi bật từ ảnh bìa album cho tính năng đổi màu theme động.
3. **Audio/Video Engine (`src/player.rs`):**
   - Tự phát hiện backend: ưu tiên `mpv` (Unix socket JSON IPC hỗ trợ pause, seek, volume, `--hwdec=auto-safe`), tự fallback sang `ffplay` (hỗ trợ `SIGSTOP`/`SIGCONT` pause/resume và tự phát hiện kết thúc bài).
4. **Giao diện `iced 0.14` (`src/main.rs`):**
   - Top bar tìm kiếm, tab *Khám phá* & *Queue*, nút bật/tắt `Audio Only` / `Video: ON`, nút bật/tắt `Color Theme`.
   - Danh sách bài hát kèm cover art cache bất đồng bộ, nút `Phát`, `+Q`, `DL`.
   - Panel bên phải hiển thị bìa lớn bài đang phát, **Lyrics**, và **Gợi ý tiếp theo**.
   - Thanh phát nhạc đáy màn hình với `Prev`, `Play/Pause`, `Next`, `Stop`, thanh tiến độ và thanh âm lượng.

### Kiểm chứng
- `cargo build`: pass không lỗi, không warning.
- `cargo test -- --nocapture`: `2 passed; 0 failed` (`load_home` trả về 100 bài, `search_tracks("lofi hip hop")` thành công, `resolve_stream` lấy được stream URL qua `rustypipe`).

### Kế hoạch các bước tiếp theo
- **Step 2:** Sửa lỗi phát HTTP 403, lỗi tự nhảy bài hàng loạt, chuyển UI sang 100% tiếng Anh. *(Đã hoàn thành)*
- **Step 3:** Tích hợp MPRIS (`D-Bus`) để điều khiển bằng phím media bàn phím & hiển thị trên thanh thông báo GNOME.
- **Step 4:** Hỗ trợ đăng nhập / import cookie đọc Playlist/Liked Music cá nhân tài khoản Free, phím tắt bàn phím, và Crossfade trên `mpv`.

---

## Step 2 — Fix lỗi phát HTTP 403, fix nhảy bài & chuyển UI sang tiếng Anh (`2026-11-28`)

### Nguyên nhân gốc rễ đã bắt được
1. **Lỗi không phát được nhạc (HTTP 403 Forbidden trong `mpv`):**
   - `yt-dlp` bản Ubuntu `2026.03.17` mặc định lấy URL qua client `ANDROID_VR` / IPv6 (hoặc để `mpv` chạy `ytdl_hook` lại), khiến CDN `googlevideo.com` trả về `403 Forbidden` khi `mpv` mở stream.
   - Chuyển sang `yt-dlp -4 --no-warnings --extractor-args "youtube:player_client=android"` kết hợp `mpv --ytdl=no` và kiểm tra HTTP `Range: bytes=0-1048575` trước khi phát thì stream mở và phát ổn định.
2. **Lỗi app tự nhảy bài liên tục qua các bài gợi ý:**
   - `PlayerEngine::tick()` trước đó trả về `true` cho *mọi* lần tiến trình con thoát (kể cả thoát sớm do lỗi `403`), khiến `Message::Tick` kích hoạt `Message::PlayNext` liên tiếp qua danh sách `related`.
   - Đồng thời các request `resolve_stream` bất đồng bộ cũ chưa có `play_request_id` để hủy kết quả trễ.

### Đã sửa
- **`src/ytm.rs`:**
  - Dùng `yt-dlp -4 --extractor-args "youtube:player_client=android"` (fallback `node` / `rustypipe` `Android`/`Ios`/`DesktopMusic`) + `url_is_playable()` kiểm tra HTTP `Range` trước khi giao cho player.
  - Chuyển cache `rustypipe_cache.json` ra `~/.cache/ytm-iced` qua `RustyPipe::builder().storage_dir(...)` và thêm vào `.gitignore`.
- **`src/player.rs`:**
  - Tách `TickEvent::{Playing, Finished, Failed(String)}`: chỉ xem là phát xong (`Finished`) khi thoát với exit code `0` và đã phát `>= 2.0s`; lỗi thật thì báo lên thanh trạng thái và **không tự nhảy bài**.
  - Thêm `--ytdl=no` và `--msg-level=all=error` cho `mpv`, bắt `stderr` khi có lỗi.
- **`src/main.rs`:**
  - Chuyển toàn bộ giao diện, nút bấm, placeholder, thông báo trạng thái sang **100% tiếng Anh**.
  - Thêm `play_request_id` chống race condition khi bấm chuyển bài nhanh, và thêm nút **`Autoplay: OFF/ON`** (mặc định `OFF` để không tự nhảy sang gợi ý ngoài ý muốn).

### Kiểm chứng
- `cargo build`: pass sạch, 0 warning.
- `cargo test -- --nocapture`: `2 passed; 0 failed` (bao gồm kiểm tra `url_is_playable` và chạy thử `mpv --no-video --ao=null --ytdl=no --length=2` phát stream thật thành công).

---

## Step 3 — Fix phát Art Track YouTube Music bằng HLS (`234`/`233`) & bắt log lỗi `mpv` (`2026-11-28`)

### Nguyên nhân gốc rễ đã bắt được
- Trên các bài **Art Track** của YouTube Music (ví dụ `G0G-AJ7jrPE` — *Honeymoon Un Deux Trois - Piano Version*):
  - `player_client=android` chỉ trả về `itag=18` bị cắt cụt còn ~63 KiB → `mpv` báo `partial file` và thoát với `exit status: 2`.
  - `TVHTML5` `140`/`251` áp đặt sleep 5s trước khi CDN cho phép tải trực tiếp nên `mpv` mở ngay lập tức bị `403`.
  - `mpv --msg-level=all=error` in lỗi ra `stdout` nên `PlayerEngine` trước đó chỉ đọc `stderr` và không hiện chi tiết lỗi.

### Đã sửa
- Cập nhật `yt-dlp` user-space tại `~/.local/bin/yt-dlp` lên bản `2026.11.23`.
- **`src/ytm.rs`:**
  - Ưu tiên lấy luồng **HLS (`m3u8` format `234`/`233`)** qua `yt-dlp -4 --js-runtimes node` (cả audio-only lẫn video+audio HLS); luồng HLS phát được ngay lập tức với `mpv --ytdl=no`, không dính delay 5s và không lỗi `403`.
  - Nâng cấp `url_is_playable()` để kiểm tra `#EXTM3U` cho link HLS và **từ chối các stream fallback < 150 KB** (loại bỏ `itag=18` 63 KiB bị cắt cụt).
  - Thêm `test_art_track_playback` test trực tiếp `G0G-AJ7jrPE` với `mpv`.
- **`src/player.rs` & `src/main.rs`:**
  - Hỗ trợ `--audio-file` cho `mpv` khi phát Video mode ghép 2 luồng HLS.
  - Bắt cả `stdout` lẫn `stderr` của `mpv` khi thoát lỗi để hiển thị nguyên nhân thật trên thanh trạng thái.

### Kiểm chứng
- `cargo build`: pass sạch, 0 warning.
- `cargo test -- --nocapture`: `3 passed; 0 failed` (phát thật `mpv` thành công cả bài thường và Art Track `G0G-AJ7jrPE`).

---

## Step 4 — Link, lưu & phát YouTube / YouTube Music Playlists (`2026-11-28`)

### Đã làm
- **`src/ytm.rs`:**
  - Thêm `SavedPlaylist`, `LoadedPlaylist`, `TrackSummary::from_video_item` (hỗ trợ cả playlist YouTube thường `PL...` lẫn playlist/album YouTube Music `OLAK5uy_...` / `MPREb_...`).
  - Thêm `parse_playlist_input()` & `looks_like_playlist_input()` tách ID từ URL YouTube / YouTube Music (`?list=...`, `/browse/MPREb_...`, `VLPL...`) hoặc ID thô.
  - Thêm `YtmClient::load_playlist()`: gọi `music_album` / `music_playlist` (mở rộng tối đa 200 bài bằng `extend_limit`) và fallback sang `playlist()` chuẩn nếu cần.
  - Lưu danh sách playlist đã link ra `~/.config/ytm-iced/playlists.json` (`load_saved_playlists` / `save_playlists`).
- **`src/main.rs`:**
  - Thêm tab **`Playlists (N)`** với thanh dán URL/ID (`Link Playlist`), danh sách playlist đã lưu (`Open`, `Play All`, `Remove`), và giao diện chi tiết playlist (`Back`, `Play All`, `Shuffle`, `+Queue All`).
  - Nhận diện thông minh link playlist ngay từ thanh **`Search`** chính.
  - Tách helper `view_track_card()` dùng chung cho *Explore*, *Playlists*, và *Queue*.

### Kiểm chứng
- `cargo build`: pass sạch, 0 warning.
- `cargo test -- --nocapture`: kiểm tra `test_parse_playlist_input` và test tải playlist thật `test_load_music_playlist`.

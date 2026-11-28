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

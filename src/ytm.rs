use std::path::PathBuf;
use std::time::Duration;

use iced::Color;
use rustypipe::client::{ClientType, RustyPipe};
use rustypipe::model::TrackItem;
use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct TrackSummary {
    pub id: String,
    pub title: String,
    pub artists: String,
    pub album: String,
    pub duration_secs: u32,
    pub cover_url: Option<String>,
}

impl TrackSummary {
    pub fn from_track_item(item: &TrackItem) -> Self {
        let artists = if item.artists.is_empty() {
            "Unknown Artist".to_string()
        } else {
            item.artists
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let album = item
            .album
            .as_ref()
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let cover_url = item
            .cover
            .iter()
            .max_by_key(|t| if t.width <= 544 { t.width } else { 100 })
            .or_else(|| item.cover.first())
            .map(|t| t.url.clone());

        Self {
            id: item.id.clone(),
            title: item.name.clone(),
            artists,
            album,
            duration_secs: item.duration.unwrap_or(0),
            cover_url,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TrackExtras {
    pub video_id: String,
    pub lyrics: Option<String>,
    pub related: Vec<TrackSummary>,
}

#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub url: String,
    pub audio_url: Option<String>,
    pub is_video: bool,
    pub source: &'static str,
}

#[derive(Clone)]
pub struct YtmClient {
    rp: RustyPipe,
    http: reqwest::Client,
}

impl YtmClient {
    pub fn new() -> Self {
        let cache_dir = dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("ytm-iced");
        let _ = std::fs::create_dir_all(&cache_dir);

        let rp = RustyPipe::builder()
            .storage_dir(cache_dir)
            .no_botguard()
            .build()
            .unwrap_or_else(|_| RustyPipe::new());
        let http = reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36")
            .build()
            .unwrap_or_default();
        Self { rp, http }
    }

    pub async fn load_home(&self) -> Result<Vec<TrackSummary>, String> {
        let query = self.rp.query();
        match query.music_new_videos().await {
            Ok(tracks) if !tracks.is_empty() => {
                Ok(tracks.iter().map(TrackSummary::from_track_item).collect())
            }
            _ => {
                let charts = query
                    .music_charts(None)
                    .await
                    .map_err(|e| format!("Failed to load charts: {e}"))?;
                Ok(charts
                    .top_tracks
                    .iter()
                    .map(TrackSummary::from_track_item)
                    .collect())
            }
        }
    }

    pub async fn search_tracks(&self, term: String) -> Result<Vec<TrackSummary>, String> {
        let term = term.trim().to_string();
        if term.is_empty() {
            return self.load_home().await;
        }
        let res = self
            .rp
            .query()
            .music_search_tracks(&term)
            .await
            .map_err(|e| format!("Search error: {e}"))?;
        Ok(res
            .items
            .items
            .iter()
            .map(TrackSummary::from_track_item)
            .collect())
    }

    pub async fn fetch_extras(&self, video_id: String) -> Result<TrackExtras, String> {
        let query = self.rp.query();
        let details = query
            .music_details(&video_id)
            .await
            .map_err(|e| format!("Details error: {e}"))?;

        let lyrics = if let Some(lid) = details.lyrics_id {
            query.music_lyrics(lid).await.ok().map(|l| {
                if l.footer.is_empty() {
                    l.body
                } else {
                    format!("{}\n\n— {}", l.body, l.footer)
                }
            })
        } else {
            None
        };

        let related = if let Some(rid) = details.related_id {
            query
                .music_related(rid)
                .await
                .map(|r| {
                    r.tracks
                        .iter()
                        .take(15)
                        .map(TrackSummary::from_track_item)
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        Ok(TrackExtras {
            video_id,
            lyrics,
            related,
        })
    }

    pub async fn url_is_playable(&self, url: &str) -> bool {
        if url.contains("m3u8") {
            let Ok(resp) = self
                .http
                .get(url)
                .timeout(Duration::from_secs(6))
                .send()
                .await
            else {
                return false;
            };
            if !resp.status().is_success() {
                return false;
            }
            return resp
                .text()
                .await
                .map(|t| t.trim_start().starts_with("#EXTM3U"))
                .unwrap_or(false);
        }

        let Ok(resp) = self
            .http
            .get(url)
            .header("Range", "bytes=0-1048575")
            .timeout(Duration::from_secs(6))
            .send()
            .await
        else {
            return false;
        };
        if !resp.status().is_success() {
            return false;
        }

        // Reject truncated/corrupt Art Track streams (e.g. ~63 KiB broken itag=18).
        let total_size = parse_total_size_from_headers(resp.headers());
        if let Some(total) = total_size {
            if total < 150_000 {
                return false;
            }
        }
        true
    }

    pub async fn resolve_stream(
        &self,
        video_id: String,
        prefer_video: bool,
    ) -> Result<ResolvedStream, String> {
        let watch_url = format!("https://music.youtube.com/watch?v={video_id}");
        let cookies = find_cookies_file();
        let has_node = has_binary("node");

        if has_binary("yt-dlp") {
            let hls_fmt = if prefer_video {
                "bestvideo[height<=720][protocol*=m3u8]+234/bestvideo[height<=720][protocol*=m3u8]+233/best[height<=720]/best"
            } else {
                "234/233/bestaudio[protocol*=m3u8]/bestaudio/best"
            };
            let android_fmt = if prefer_video {
                "best[height<=720]/best"
            } else {
                "bestaudio/best"
            };

            let mut hls_args = vec!["-4", "--no-warnings"];
            if has_node {
                hls_args.extend(["--js-runtimes", "node"]);
            }
            hls_args.extend(["-f", hls_fmt, "--no-playlist", "-g"]);

            let android_args = vec![
                "-4",
                "--no-warnings",
                "--extractor-args",
                "youtube:player_client=android",
                "-f",
                android_fmt,
                "--no-playlist",
                "-g",
            ];

            let candidates = [("yt-dlp(hls)", hls_args), ("yt-dlp(android)", android_args)];

            for (label, base_args) in candidates {
                let mut cmd = Command::new("yt-dlp");
                cmd.args(&base_args);
                if let Some(c) = &cookies {
                    cmd.arg("--cookies").arg(c);
                }
                cmd.arg(&watch_url);

                if let Ok(out) = cmd.output().await {
                    if out.status.success() {
                        let s = String::from_utf8_lossy(&out.stdout);
                        let urls: Vec<String> = s
                            .lines()
                            .map(str::trim)
                            .filter(|l| l.starts_with("http"))
                            .take(2)
                            .map(ToString::to_string)
                            .collect();

                        if let Some(primary) = urls.first() {
                            let primary_ok = self.url_is_playable(primary).await;
                            let secondary = urls.get(1).cloned();
                            let secondary_ok = match &secondary {
                                Some(sec) => self.url_is_playable(sec).await,
                                None => true,
                            };

                            if primary_ok && secondary_ok {
                                let source = if label == "yt-dlp(hls)" && !primary.contains("m3u8") {
                                    "yt-dlp"
                                } else {
                                    label
                                };
                                return Ok(ResolvedStream {
                                    url: primary.clone(),
                                    audio_url: secondary,
                                    is_video: prefer_video,
                                    source,
                                });
                            }
                        }
                    }
                }
            }
        }

        // Pure-Rust fallback via RustyPipe.
        let player = self
            .rp
            .query()
            .player_from_clients(
                &video_id,
                &[ClientType::Android, ClientType::Ios, ClientType::DesktopMusic],
            )
            .await
            .map_err(|e| format!("Stream resolve error: {e}"))?;

        if prefer_video {
            let mut video_candidates: Vec<_> = player.video_streams.iter().collect();
            video_candidates.sort_by_key(|v| {
                let cap = if v.height <= 720 { v.height } else { 0 };
                (cap, v.bitrate)
            });
            video_candidates.reverse();

            for vs in video_candidates {
                if self.url_is_playable(&vs.url).await {
                    return Ok(ResolvedStream {
                        url: vs.url.clone(),
                        audio_url: None,
                        is_video: true,
                        source: "rustypipe",
                    });
                }
            }
        }

        let mut audio_candidates: Vec<_> = player.audio_streams.iter().collect();
        audio_candidates.sort_by_key(|a| std::cmp::Reverse(a.bitrate));
        for audio in audio_candidates {
            if self.url_is_playable(&audio.url).await {
                return Ok(ResolvedStream {
                    url: audio.url.clone(),
                    audio_url: None,
                    is_video: false,
                    source: "rustypipe",
                });
            }
        }

        for vs in &player.video_streams {
            if self.url_is_playable(&vs.url).await {
                return Ok(ResolvedStream {
                    url: vs.url.clone(),
                    audio_url: None,
                    is_video: prefer_video,
                    source: "rustypipe",
                });
            }
        }

        Err("No playable stream passed HTTP check (try updating yt-dlp)".to_string())
    }

    pub async fn fetch_image_bytes(&self, url: String) -> Result<Vec<u8>, String> {
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("Image HTTP error: {e}"))?;
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Image bytes error: {e}"))?;
        Ok(bytes.to_vec())
    }

    pub async fn download_track(&self, track: TrackSummary) -> Result<PathBuf, String> {
        let out_dir = dirs::audio_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Music"))
            .join("YTM");
        tokio::fs::create_dir_all(&out_dir)
            .await
            .map_err(|e| format!("Cannot create {}: {e}", out_dir.display()))?;

        let safe_name = sanitize_filename(&format!("{} - {}", track.artists, track.title));

        if has_binary("yt-dlp") {
            let out_tpl = out_dir.join(format!("{safe_name}.%(ext)s"));
            let url = format!("https://music.youtube.com/watch?v={}", track.id);
            let cookies = find_cookies_file();
            let has_node = has_binary("node");

            for use_node_default in [true, false] {
                let mut cmd = Command::new("yt-dlp");
                cmd.args(["-4", "--no-warnings"]);
                if use_node_default {
                    if has_node {
                        cmd.args(["--js-runtimes", "node"]);
                    }
                } else {
                    cmd.args(["--extractor-args", "youtube:player_client=android"]);
                }
                if let Some(c) = &cookies {
                    cmd.arg("--cookies").arg(c);
                }
                cmd.args([
                    "-x",
                    "--audio-format",
                    "m4a",
                    "--embed-thumbnail",
                    "--add-metadata",
                    "-o",
                    &out_tpl.to_string_lossy(),
                    &url,
                ]);
                if let Ok(out) = cmd.output().await {
                    if out.status.success() {
                        return Ok(out_dir.join(format!("{safe_name}.m4a")));
                    }
                }
            }
        }

        let stream = self.resolve_stream(track.id.clone(), false).await?;
        let raw_path = out_dir.join(format!("{safe_name}.tmp"));
        let final_path = out_dir.join(format!("{safe_name}.m4a"));

        let bytes = self
            .http
            .get(&stream.url)
            .send()
            .await
            .map_err(|e| format!("Download request error: {e}"))?
            .bytes()
            .await
            .map_err(|e| format!("Download read error: {e}"))?;

        tokio::fs::write(&raw_path, &bytes)
            .await
            .map_err(|e| format!("Write error: {e}"))?;

        if has_binary("ffmpeg") {
            let conv = Command::new("ffmpeg")
                .args([
                    "-y",
                    "-i",
                    &raw_path.to_string_lossy(),
                    "-vn",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                    &final_path.to_string_lossy(),
                ])
                .output()
                .await;
            if let Ok(o) = conv {
                if o.status.success() {
                    let _ = tokio::fs::remove_file(&raw_path).await;
                    return Ok(final_path);
                }
            }
        }

        let fallback_path = out_dir.join(format!("{safe_name}.audio"));
        tokio::fs::rename(&raw_path, &fallback_path)
            .await
            .map_err(|e| format!("Rename error: {e}"))?;
        Ok(fallback_path)
    }
}

fn parse_total_size_from_headers(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    if let Some(cr) = headers
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
    {
        if let Some((_, total_str)) = cr.split_once('/') {
            if let Ok(total) = total_str.trim().parse::<u64>() {
                return Some(total);
            }
        }
    }
    if let Some(cl) = headers
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
    {
        if let Ok(len) = cl.trim().parse::<u64>() {
            return Some(len);
        }
    }
    None
}

pub fn extract_accent_color(bytes: &[u8]) -> Option<Color> {
    let img = image::load_from_memory(bytes).ok()?;
    let small = img.thumbnail(32, 32).to_rgb8();
    let mut best: Option<(f32, f32, f32, f32)> = None;

    for px in small.pixels() {
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let sat = if max > 0.001 { (max - min) / max } else { 0.0 };

        if luma < 0.18 || luma > 0.85 {
            continue;
        }
        let score = sat * (1.0 - (luma - 0.55).abs());
        if best.map_or(true, |b_val| score > b_val.3) {
            best = Some((r, g, b, score));
        }
    }

    best.map(|(r, g, b, _)| {
        let boost = 1.15;
        Color::from_rgb(
            (r * boost).clamp(0.25, 0.95),
            (g * boost).clamp(0.25, 0.95),
            (b * boost).clamp(0.25, 0.95),
        )
    })
}

pub fn has_binary(name: &str) -> bool {
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            if dir.join(name).is_file() {
                return true;
            }
        }
    }
    false
}

fn find_cookies_file() -> Option<PathBuf> {
    let p = dirs::config_dir()?.join("ytm-iced").join("cookies.txt");
    if p.is_file() {
        Some(p)
    } else {
        None
    }
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn format_duration(secs: u32) -> String {
    let m = secs / 60;
    let s = secs % 60;
    format!("{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_and_sanitize() {
        assert_eq!(format_duration(185), "03:05");
        assert_eq!(sanitize_filename("Artist / Song: Test?"), "Artist _ Song_ Test_");
    }

    async fn verify_video_playback(client: &YtmClient, video_id: &str) {
        let stream = client
            .resolve_stream(video_id.to_string(), false)
            .await
            .expect("resolve_stream failed");
        println!("Resolved stream for {video_id}: {}", stream.source);
        assert!(
            client.url_is_playable(&stream.url).await,
            "Resolved URL is not playable for {video_id}"
        );

        if has_binary("mpv") {
            let status = Command::new("mpv")
                .args([
                    "--no-video",
                    "--ao=null",
                    "--ytdl=no",
                    "--length=2",
                    "--msg-level=all=error",
                    "--",
                    &stream.url,
                ])
                .status()
                .await
                .expect("failed to spawn mpv");
            assert!(
                status.success(),
                "mpv playback smoke test failed for {video_id}: {status}"
            );
        }
    }

    #[tokio::test]
    async fn test_ytm_search_and_stream() {
        let client = YtmClient::new();
        let home = client.load_home().await;
        assert!(home.is_ok(), "load_home failed: {:?}", home.err());
        let tracks = home.unwrap();
        assert!(!tracks.is_empty(), "load_home returned 0 tracks");
        println!(
            "Home loaded {} tracks; first: {} - {}",
            tracks.len(),
            tracks[0].title,
            tracks[0].artists
        );

        let searched = client.search_tracks("lofi hip hop".to_string()).await;
        assert!(searched.is_ok(), "search failed: {:?}", searched.err());
        let st = searched.unwrap();
        assert!(!st.is_empty(), "search returned 0 tracks");

        verify_video_playback(&client, &st[0].id).await;
    }

    #[tokio::test]
    async fn test_art_track_playback() {
        let client = YtmClient::new();
        // "Honeymoon Un Deux Trois - Piano Version" (YouTube Music Art Track)
        verify_video_playback(&client, "G0G-AJ7jrPE").await;
    }
}

use std::path::PathBuf;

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
        // Pick medium-sized thumbnail if available for fast loading + crisp display.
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
        let rp = RustyPipe::builder()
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

    pub async fn resolve_stream(
        &self,
        video_id: String,
        prefer_video: bool,
    ) -> Result<ResolvedStream, String> {
        // Prefer yt-dlp if user has it installed (handles n-sig / PO tokens best).
        if has_binary("yt-dlp") {
            let fmt = if prefer_video {
                "best[height<=720]/best"
            } else {
                "bestaudio/best"
            };
            let url = format!("https://music.youtube.com/watch?v={video_id}");
            let mut cmd = Command::new("yt-dlp");
            cmd.args(["-f", fmt, "--no-playlist", "-g", &url]);
            if let Some(cookies) = find_cookies_file() {
                cmd.args(["--cookies", &cookies.to_string_lossy()]);
            }
            if let Ok(out) = cmd.output().await {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout);
                    if let Some(first_url) = s.lines().find(|l| l.starts_with("http")) {
                        return Ok(ResolvedStream {
                            url: first_url.trim().to_string(),
                            is_video: prefer_video,
                            source: "yt-dlp",
                        });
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
                &[ClientType::Ios, ClientType::Android, ClientType::DesktopMusic],
            )
            .await
            .map_err(|e| format!("Stream resolve error: {e}"))?;

        if prefer_video {
            if let Some(vs) = player
                .video_streams
                .iter()
                .filter(|v| v.height <= 720)
                .max_by_key(|v| v.height)
                .or_else(|| player.video_streams.first())
            {
                return Ok(ResolvedStream {
                    url: vs.url.clone(),
                    is_video: true,
                    source: "rustypipe",
                });
            }
        }

        if let Some(audio) = player
            .audio_streams
            .iter()
            .max_by_key(|a| a.bitrate)
        {
            return Ok(ResolvedStream {
                url: audio.url.clone(),
                is_video: false,
                source: "rustypipe",
            });
        }

        if let Some(vs) = player.video_streams.first() {
            return Ok(ResolvedStream {
                url: vs.url.clone(),
                is_video: prefer_video,
                source: "rustypipe",
            });
        }

        Err("No playable stream found for this track".to_string())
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
            .map_err(|e| format!("Cannot create {:?}: {e}", out_dir))?;

        let safe_name = sanitize_filename(&format!("{} - {}", track.artists, track.title));

        if has_binary("yt-dlp") {
            let out_tpl = out_dir.join(format!("{safe_name}.%(ext)s"));
            let url = format!("https://music.youtube.com/watch?v={}", track.id);
            let out = Command::new("yt-dlp")
                .args([
                    "-x",
                    "--audio-format",
                    "m4a",
                    "--embed-thumbnail",
                    "--add-metadata",
                    "-o",
                    &out_tpl.to_string_lossy(),
                    &url,
                ])
                .output()
                .await
                .map_err(|e| format!("yt-dlp failed: {e}"))?;
            if out.status.success() {
                return Ok(out_dir.join(format!("{safe_name}.m4a")));
            }
        }

        // Pure-Rust stream download + optional ffmpeg remux to .m4a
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

        // Favor vibrant colors with comfortable brightness for dark theme contrast.
        if luma < 0.18 || luma > 0.85 {
            continue;
        }
        let score = sat * (1.0 - (luma - 0.55).abs());
        if best.map_or(true, |b_val| score > b_val.3) {
            best = Some((r, g, b, score));
        }
    }

    best.map(|(r, g, b, _)| {
        // Lift dark saturated colors slightly so text/buttons pop cleanly.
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

    #[tokio::test]
    async fn test_ytm_search_and_stream() {
        let client = YtmClient::new();
        let home = client.load_home().await;
        assert!(home.is_ok(), "load_home failed: {:?}", home.err());
        let tracks = home.unwrap();
        assert!(!tracks.is_empty(), "load_home returned 0 tracks");
        println!("Home loaded {} tracks; first: {} - {}", tracks.len(), tracks[0].title, tracks[0].artists);

        let searched = client.search_tracks("lofi hip hop".to_string()).await;
        assert!(searched.is_ok(), "search failed: {:?}", searched.err());
        let st = searched.unwrap();
        assert!(!st.is_empty(), "search returned 0 tracks");

        let stream = client.resolve_stream(st[0].id.clone(), false).await;
        println!("Resolved stream for {}: {:?}", st[0].id, stream.as_ref().map(|s| s.source));
        assert!(stream.is_ok(), "resolve_stream failed: {:?}", stream.err());
    }
}

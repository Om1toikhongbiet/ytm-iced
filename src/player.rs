use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::ytm::has_binary;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Mpv,
    Ffplay,
    None,
}

impl BackendKind {
    pub fn detect() -> Self {
        if has_binary("mpv") {
            Self::Mpv
        } else if has_binary("ffplay") {
            Self::Ffplay
        } else {
            Self::None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mpv => "mpv (IPC)",
            Self::Ffplay => "ffplay",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickEvent {
    Playing,
    Finished,
    Failed(String),
}

pub struct PlayerEngine {
    pub backend: BackendKind,
    child: Option<Child>,
    ipc_path: PathBuf,
    current_url: Option<String>,
    current_video_mode: bool,
    pub is_playing: bool,
    pub is_paused: bool,
    pub volume: f32,
    pub elapsed_secs: f32,
    started_at: Option<Instant>,
    accumulated_secs: f32,
}

impl PlayerEngine {
    pub fn new() -> Self {
        let ipc_path =
            std::env::temp_dir().join(format!("ytm-iced-mpv-{}.sock", std::process::id()));
        Self {
            backend: BackendKind::detect(),
            child: None,
            ipc_path,
            current_url: None,
            current_video_mode: false,
            is_playing: false,
            is_paused: false,
            volume: 80.0,
            elapsed_secs: 0.0,
            started_at: None,
            accumulated_secs: 0.0,
        }
    }

    pub fn play(
        &mut self,
        url: &str,
        audio_url: Option<&str>,
        video_mode: bool,
    ) -> Result<(), String> {
        self.stop();
        self.current_url = Some(url.to_string());
        self.current_video_mode = video_mode;
        self.elapsed_secs = 0.0;
        self.accumulated_secs = 0.0;

        match self.backend {
            BackendKind::Mpv => {
                let _ = std::fs::remove_file(&self.ipc_path);
                let mut cmd = Command::new("mpv");
                cmd.arg("--ytdl=no")
                    .arg("--msg-level=all=error")
                    .arg(format!("--volume={}", self.volume as u32))
                    .arg(format!("--input-ipc-server={}", self.ipc_path.display()));
                if let Some(aurl) = audio_url {
                    cmd.arg(format!("--audio-file={aurl}"));
                }
                if video_mode {
                    cmd.arg("--hwdec=auto-safe");
                } else {
                    cmd.arg("--force-window=no").arg("--no-video");
                }
                cmd.arg("--")
                    .arg(url)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());

                let child = cmd
                    .spawn()
                    .map_err(|e| format!("Failed to spawn mpv: {e}"))?;
                self.child = Some(child);
                self.is_playing = true;
                self.is_paused = false;
                self.started_at = Some(Instant::now());
                Ok(())
            }
            BackendKind::Ffplay => {
                let mut cmd = Command::new("ffplay");
                cmd.args([
                    "-autoexit",
                    "-loglevel",
                    "error",
                    "-volume",
                    &format!("{}", self.volume as u32),
                ]);
                if !video_mode {
                    cmd.arg("-nodisp");
                }
                cmd.arg(url)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped());

                let child = cmd
                    .spawn()
                    .map_err(|e| format!("Failed to spawn ffplay: {e}"))?;
                self.child = Some(child);
                self.is_playing = true;
                self.is_paused = false;
                self.started_at = Some(Instant::now());
                Ok(())
            }
            BackendKind::None => {
                Err("No audio player found (install mpv or ffmpeg)".to_string())
            }
        }
    }

    pub fn toggle_pause(&mut self) {
        if !self.is_playing {
            return;
        }
        match self.backend {
            BackendKind::Mpv => {
                self.is_paused = !self.is_paused;
                let _ = self.mpv_cmd(&format!(
                    r#"{{"command": ["set_property", "pause", {}]}}"#,
                    self.is_paused
                ));
                if self.is_paused {
                    if let Some(st) = self.started_at.take() {
                        self.accumulated_secs += st.elapsed().as_secs_f32();
                    }
                } else {
                    self.started_at = Some(Instant::now());
                }
            }
            BackendKind::Ffplay => {
                if let Some(child) = &self.child {
                    let sig = if self.is_paused { "-CONT" } else { "-STOP" };
                    let _ = Command::new("kill")
                        .args([sig, &child.id().to_string()])
                        .status();
                    self.is_paused = !self.is_paused;
                    if self.is_paused {
                        if let Some(st) = self.started_at.take() {
                            self.accumulated_secs += st.elapsed().as_secs_f32();
                        }
                    } else {
                        self.started_at = Some(Instant::now());
                    }
                }
            }
            BackendKind::None => {}
        }
    }

    pub fn set_volume(&mut self, vol: f32) {
        self.volume = vol.clamp(0.0, 100.0);
        if self.backend == BackendKind::Mpv && self.is_playing {
            let _ = self.mpv_cmd(&format!(
                r#"{{"command": ["set_property", "volume", {}]}}"#,
                self.volume as u32
            ));
        }
    }

    pub fn seek_to(&mut self, secs: f32) {
        if self.backend == BackendKind::Mpv && self.is_playing {
            let _ = self.mpv_cmd(&format!(
                r#"{{"command": ["seek", {:.1}, "absolute"]}}"#,
                secs.max(0.0)
            ));
            self.elapsed_secs = secs.max(0.0);
            self.accumulated_secs = self.elapsed_secs;
            if !self.is_paused {
                self.started_at = Some(Instant::now());
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            if self.is_paused && self.backend == BackendKind::Ffplay {
                let _ = Command::new("kill")
                    .args(["-CONT", &child.id().to_string()])
                    .status();
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_file(&self.ipc_path);
        self.is_playing = false;
        self.is_paused = false;
        self.elapsed_secs = 0.0;
        self.accumulated_secs = 0.0;
        self.started_at = None;
    }

    pub fn tick(&mut self) -> TickEvent {
        if !self.is_playing {
            return TickEvent::Playing;
        }
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let played_secs = self.elapsed_secs;
                    let mut err_detail = String::new();
                    if let Some(mut stderr) = child.stderr.take() {
                        let mut buf = String::new();
                        let _ = stderr.read_to_string(&mut buf);
                        if let Some(last_line) = buf.lines().rev().find(|l| !l.trim().is_empty()) {
                            err_detail = last_line.trim().to_string();
                        }
                    }
                    if err_detail.is_empty() {
                        if let Some(mut stdout) = child.stdout.take() {
                            let mut buf = String::new();
                            let _ = stdout.read_to_string(&mut buf);
                            if let Some(last_line) =
                                buf.lines().rev().find(|l| !l.trim().is_empty())
                            {
                                err_detail = last_line.trim().to_string();
                            }
                        }
                    }

                    self.child = None;
                    let _ = std::fs::remove_file(&self.ipc_path);
                    self.is_playing = false;
                    self.is_paused = false;
                    self.elapsed_secs = 0.0;
                    self.accumulated_secs = 0.0;
                    self.started_at = None;

                    if status.success() && played_secs >= 2.0 {
                        return TickEvent::Finished;
                    }
                    let msg = if err_detail.is_empty() {
                        format!("Player exited prematurely ({status})")
                    } else {
                        err_detail
                    };
                    return TickEvent::Failed(msg);
                }
                Ok(None) => {}
                Err(e) => {
                    return TickEvent::Failed(format!("Player wait error: {e}"));
                }
            }
        }

        if self.backend == BackendKind::Mpv {
            if let Some(pos) = self.mpv_get_time_pos() {
                self.elapsed_secs = pos;
                return TickEvent::Playing;
            }
        }

        if !self.is_paused {
            if let Some(st) = self.started_at {
                self.elapsed_secs = self.accumulated_secs + st.elapsed().as_secs_f32();
            }
        }
        TickEvent::Playing
    }

    fn mpv_cmd(&self, json_line: &str) -> Result<String, ()> {
        let mut stream = UnixStream::connect(&self.ipc_path).map_err(|_| ())?;
        stream
            .set_read_timeout(Some(Duration::from_millis(80)))
            .ok();
        stream.write_all(json_line.as_bytes()).map_err(|_| ())?;
        stream.write_all(b"\n").map_err(|_| ())?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        let _ = reader.read_line(&mut line);
        Ok(line)
    }

    fn mpv_get_time_pos(&self) -> Option<f32> {
        let resp = self
            .mpv_cmd(r#"{"command": ["get_property", "time-pos"]}"#)
            .ok()?;
        let v: serde_json::Value = serde_json::from_str(&resp).ok()?;
        v.get("data")?.as_f64().map(|x| x as f32)
    }
}

impl Drop for PlayerEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

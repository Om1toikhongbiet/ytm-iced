mod player;
mod ytm;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use iced::theme::Palette;
use iced::widget::{
    button, column, container, image, row, scrollable, slider, space, text, text_input,
};
use iced::{Alignment, Color, ContentFit, Element, Length, Subscription, Task, Theme, color};

use player::{BackendKind, PlayerEngine, TickEvent};
use ytm::{
    ResolvedStream, TrackExtras, TrackSummary, YtmClient, extract_accent_color, format_duration,
};

pub fn main() -> iced::Result {
    iced::application(YtmApp::boot, YtmApp::update, YtmApp::view)
        .title("YTM Iced")
        .theme(YtmApp::theme)
        .subscription(YtmApp::subscription)
        .window_size((1080.0, 700.0))
        .run()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewTab {
    Explore,
    Queue,
}

#[derive(Debug, Clone)]
enum Message {
    SearchChanged(String),
    SearchSubmitted,
    LoadHome,
    HomeLoaded(Result<Vec<TrackSummary>, String>),
    SearchLoaded(Result<Vec<TrackSummary>, String>),
    SelectTab(ViewTab),
    PlayTrack(TrackSummary),
    StreamResolved {
        request_id: u64,
        track: TrackSummary,
        result: Result<ResolvedStream, String>,
    },
    ExtrasLoaded(Result<TrackExtras, String>),
    CoverLoaded {
        url: String,
        is_now_playing: bool,
        result: Result<Vec<u8>, String>,
    },
    AddToQueue(TrackSummary),
    PlayNext,
    PlayPrev,
    TogglePause,
    StopPlayback,
    VolumeChanged(f32),
    SeekChanged(f32),
    ToggleVideoMode,
    ToggleAutoplay,
    ToggleAlbumTheme,
    DownloadTrack(TrackSummary),
    DownloadFinished {
        title: String,
        result: Result<PathBuf, String>,
    },
    Tick,
}

struct YtmApp {
    client: YtmClient,
    player: PlayerEngine,
    search_input: String,
    active_tab: ViewTab,
    tracks: Vec<TrackSummary>,
    queue: Vec<TrackSummary>,
    history: Vec<TrackSummary>,
    now_playing: Option<TrackSummary>,
    lyrics: Option<String>,
    related: Vec<TrackSummary>,
    cover_cache: HashMap<String, (image::Handle, Option<Color>)>,
    loading_covers: HashSet<String>,
    accent_color: Color,
    album_color_theme: bool,
    video_mode: bool,
    autoplay_related: bool,
    play_request_id: u64,
    is_loading: bool,
    status_msg: String,
    stream_source: Option<&'static str>,
}

impl YtmApp {
    fn boot() -> (Self, Task<Message>) {
        let client = YtmClient::new();
        let player = PlayerEngine::new();
        let backend_note = match player.backend {
            BackendKind::Mpv => "Ready (engine: mpv)".to_string(),
            BackendKind::Ffplay => {
                "Ready (engine: ffplay — install mpv for seeking)".to_string()
            }
            BackendKind::None => "Warning: install mpv or ffmpeg to play audio".to_string(),
        };

        let app = Self {
            client: client.clone(),
            player,
            search_input: String::new(),
            active_tab: ViewTab::Explore,
            tracks: Vec::new(),
            queue: Vec::new(),
            history: Vec::new(),
            now_playing: None,
            lyrics: None,
            related: Vec::new(),
            cover_cache: HashMap::new(),
            loading_covers: HashSet::new(),
            accent_color: color!(0xff4d6d),
            album_color_theme: true,
            video_mode: false,
            autoplay_related: false,
            play_request_id: 0,
            is_loading: true,
            status_msg: backend_note,
            stream_source: None,
        };

        let task = Task::perform(async move { client.load_home().await }, Message::HomeLoaded);
        (app, task)
    }

    fn theme(&self) -> Theme {
        let accent = if self.album_color_theme {
            self.accent_color
        } else {
            color!(0xff4d6d)
        };
        Theme::custom(
            "YTM Dynamic",
            Palette {
                background: color!(0x101216),
                text: color!(0xf1f3f5),
                primary: accent,
                success: color!(0x2ec4b6),
                warning: color!(0xffbe0b),
                danger: color!(0xe63946),
            },
        )
    }

    fn subscription(&self) -> Subscription<Message> {
        if self.player.is_playing {
            iced::time::every(Duration::from_millis(500)).map(|_| Message::Tick)
        } else {
            Subscription::none()
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SearchChanged(val) => {
                self.search_input = val;
                Task::none()
            }
            Message::SearchSubmitted => {
                self.is_loading = true;
                self.active_tab = ViewTab::Explore;
                self.status_msg = format!("Searching \"{}\"...", self.search_input);
                let client = self.client.clone();
                let q = self.search_input.clone();
                Task::perform(
                    async move { client.search_tracks(q).await },
                    Message::SearchLoaded,
                )
            }
            Message::LoadHome => {
                self.is_loading = true;
                self.active_tab = ViewTab::Explore;
                self.status_msg = "Loading Explore...".to_string();
                let client = self.client.clone();
                Task::perform(async move { client.load_home().await }, Message::HomeLoaded)
            }
            Message::HomeLoaded(res) | Message::SearchLoaded(res) => {
                self.is_loading = false;
                match res {
                    Ok(list) => {
                        self.status_msg = format!("Loaded {} tracks", list.len());
                        let tasks = self.queue_cover_fetches(&list, false);
                        self.tracks = list;
                        Task::batch(tasks)
                    }
                    Err(e) => {
                        self.status_msg = e;
                        Task::none()
                    }
                }
            }
            Message::SelectTab(tab) => {
                self.active_tab = tab;
                Task::none()
            }
            Message::PlayTrack(track) => self.start_playing(track, true),
            Message::StreamResolved {
                request_id,
                track,
                result,
            } => {
                if request_id != self.play_request_id {
                    return Task::none();
                }
                self.is_loading = false;
                match result {
                    Ok(stream) => {
                        self.stream_source = Some(stream.source);
                        if let Err(e) = self.player.play(
                            &stream.url,
                            stream.audio_url.as_deref(),
                            stream.is_video,
                        ) {
                            self.status_msg = e;
                        } else {
                            self.status_msg = format!(
                                "Playing: {} — {} ({})",
                                track.title, track.artists, stream.source
                            );
                        }
                    }
                    Err(e) => {
                        self.status_msg = format!("Stream error: {e}");
                    }
                }
                Task::none()
            }
            Message::ExtrasLoaded(res) => {
                if let Ok(extras) = res {
                    if self.now_playing.as_ref().map(|t| &t.id) == Some(&extras.video_id) {
                        self.lyrics = extras.lyrics;
                        let tasks = self.queue_cover_fetches(&extras.related, false);
                        self.related = extras.related;
                        return Task::batch(tasks);
                    }
                }
                Task::none()
            }
            Message::CoverLoaded {
                url,
                is_now_playing,
                result,
            } => {
                self.loading_covers.remove(&url);
                if let Ok(bytes) = result {
                    let accent = extract_accent_color(&bytes);
                    if is_now_playing {
                        if let Some(c) = accent {
                            self.accent_color = c;
                        }
                    }
                    let handle = image::Handle::from_bytes(bytes);
                    self.cover_cache.insert(url, (handle, accent));
                }
                Task::none()
            }
            Message::AddToQueue(track) => {
                self.status_msg = format!("Added to queue: {}", track.title);
                self.queue.push(track);
                Task::none()
            }
            Message::PlayNext => self.advance_track(true),
            Message::PlayPrev => {
                if let Some(prev) = self.history.pop() {
                    return self.start_playing(prev, false);
                }
                Task::none()
            }
            Message::TogglePause => {
                if !self.player.is_playing {
                    if let Some(cur) = self.now_playing.clone() {
                        return self.start_playing(cur, false);
                    }
                } else {
                    self.player.toggle_pause();
                }
                Task::none()
            }
            Message::StopPlayback => {
                self.player.stop();
                self.status_msg = "Playback stopped".to_string();
                Task::none()
            }
            Message::VolumeChanged(v) => {
                self.player.set_volume(v);
                Task::none()
            }
            Message::SeekChanged(pos) => {
                self.player.seek_to(pos);
                Task::none()
            }
            Message::ToggleVideoMode => {
                self.video_mode = !self.video_mode;
                if let Some(cur) = self.now_playing.clone() {
                    return self.start_playing(cur, false);
                }
                Task::none()
            }
            Message::ToggleAutoplay => {
                self.autoplay_related = !self.autoplay_related;
                self.status_msg = if self.autoplay_related {
                    "Autoplay related tracks: ON".to_string()
                } else {
                    "Autoplay related tracks: OFF".to_string()
                };
                Task::none()
            }
            Message::ToggleAlbumTheme => {
                self.album_color_theme = !self.album_color_theme;
                Task::none()
            }
            Message::DownloadTrack(track) => {
                self.status_msg = format!("Downloading {}...", track.title);
                let client = self.client.clone();
                let title = track.title.clone();
                Task::perform(
                    async move { client.download_track(track).await },
                    move |result| Message::DownloadFinished { title, result },
                )
            }
            Message::DownloadFinished { title, result } => {
                match result {
                    Ok(path) => {
                        self.status_msg = format!("Downloaded \"{title}\" -> {}", path.display());
                    }
                    Err(e) => {
                        self.status_msg = format!("Download failed \"{title}\": {e}");
                    }
                }
                Task::none()
            }
            Message::Tick => match self.player.tick() {
                TickEvent::Playing => Task::none(),
                TickEvent::Finished => self.advance_track(self.autoplay_related),
                TickEvent::Failed(err) => {
                    self.status_msg = format!("Playback error: {err}");
                    Task::none()
                }
            },
        }
    }

    fn advance_track(&mut self, allow_related: bool) -> Task<Message> {
        if !self.queue.is_empty() {
            let next = self.queue.remove(0);
            return self.start_playing(next, true);
        }
        if allow_related {
            let cur_id = self.now_playing.as_ref().map(|t| t.id.clone());
            while !self.related.is_empty() {
                let candidate = self.related.remove(0);
                if Some(&candidate.id) != cur_id.as_ref() {
                    return self.start_playing(candidate, true);
                }
            }
        }
        self.status_msg = "Queue is empty.".to_string();
        Task::none()
    }

    fn start_playing(&mut self, track: TrackSummary, push_history: bool) -> Task<Message> {
        self.player.stop();
        self.play_request_id = self.play_request_id.wrapping_add(1);
        let request_id = self.play_request_id;

        if push_history {
            if let Some(prev) = self.now_playing.clone() {
                if prev.id != track.id {
                    self.history.push(prev);
                }
            }
        }

        self.is_loading = true;
        self.lyrics = None;
        self.now_playing = Some(track.clone());
        self.status_msg = format!("Resolving stream: {}...", track.title);

        let mut tasks = Vec::new();
        if let Some(url) = track.cover_url.clone() {
            if let Some((_, Some(accent))) = self.cover_cache.get(&url) {
                self.accent_color = *accent;
            } else if !self.cover_cache.contains_key(&url) {
                let client = self.client.clone();
                let u = url.clone();
                self.loading_covers.insert(u.clone());
                tasks.push(Task::perform(
                    async move { client.fetch_image_bytes(u).await },
                    move |result| Message::CoverLoaded {
                        url,
                        is_now_playing: true,
                        result,
                    },
                ));
            }
        }

        let client_stream = self.client.clone();
        let track_for_stream = track.clone();
        let video_mode = self.video_mode;
        tasks.push(Task::perform(
            async move {
                let result = client_stream
                    .resolve_stream(track_for_stream.id.clone(), video_mode)
                    .await;
                (track_for_stream, result)
            },
            move |(track, result)| Message::StreamResolved {
                request_id,
                track,
                result,
            },
        ));

        let client_extras = self.client.clone();
        let vid = track.id;
        tasks.push(Task::perform(
            async move { client_extras.fetch_extras(vid).await },
            Message::ExtrasLoaded,
        ));

        Task::batch(tasks)
    }

    fn queue_cover_fetches(
        &mut self,
        list: &[TrackSummary],
        is_now_playing: bool,
    ) -> Vec<Task<Message>> {
        let mut tasks = Vec::new();
        for t in list.iter().take(25) {
            if let Some(url) = &t.cover_url {
                if !self.cover_cache.contains_key(url) && !self.loading_covers.contains(url) {
                    let u = url.clone();
                    let u_msg = url.clone();
                    let client = self.client.clone();
                    self.loading_covers.insert(u.clone());
                    tasks.push(Task::perform(
                        async move { client.fetch_image_bytes(u).await },
                        move |result| Message::CoverLoaded {
                            url: u_msg,
                            is_now_playing,
                            result,
                        },
                    ));
                }
            }
        }
        tasks
    }

    fn view(&self) -> Element<'_, Message> {
        let top_bar = self.view_top_bar();
        let main_area = row![self.view_track_list(), self.view_side_panel()]
            .spacing(12)
            .height(Length::Fill);

        let player_bar = self.view_player_bar();

        container(
            column![top_bar, main_area, player_bar]
                .spacing(12)
                .padding(14),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn view_top_bar(&self) -> Element<'_, Message> {
        let search_box = text_input("Search songs, artists on YouTube Music...", &self.search_input)
            .on_input(Message::SearchChanged)
            .on_submit(Message::SearchSubmitted)
            .padding(9)
            .width(Length::FillPortion(3));

        let search_btn = button(text("Search"))
            .padding([8, 12])
            .on_press(Message::SearchSubmitted);

        let home_btn = button(text(if self.active_tab == ViewTab::Explore {
            "• Explore"
        } else {
            "Explore"
        }))
        .padding([8, 12])
        .on_press(Message::LoadHome);

        let queue_btn = button(text(format!(
            "{}Queue ({})",
            if self.active_tab == ViewTab::Queue {
                "• "
            } else {
                ""
            },
            self.queue.len()
        )))
        .padding([8, 12])
        .on_press(Message::SelectTab(ViewTab::Queue));

        let video_btn = button(text(if self.video_mode {
            "Video: ON"
        } else {
            "Audio Only"
        }))
        .padding([8, 10])
        .on_press(Message::ToggleVideoMode);

        let autoplay_btn = button(text(if self.autoplay_related {
            "Autoplay: ON"
        } else {
            "Autoplay: OFF"
        }))
        .padding([8, 10])
        .on_press(Message::ToggleAutoplay);

        let theme_btn = button(text(if self.album_color_theme {
            "Theme: Dynamic"
        } else {
            "Theme: Static"
        }))
        .padding([8, 10])
        .on_press(Message::ToggleAlbumTheme);

        row![
            text("YTM Iced").size(20),
            search_box,
            search_btn,
            home_btn,
            queue_btn,
            video_btn,
            autoplay_btn,
            theme_btn,
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    }

    fn view_track_list(&self) -> Element<'_, Message> {
        let list_ref = match self.active_tab {
            ViewTab::Explore => &self.tracks,
            ViewTab::Queue => &self.queue,
        };

        let mut list_col = column![].spacing(6);

        if self.is_loading && list_ref.is_empty() {
            list_col = list_col.push(text("Loading YouTube Music...").size(15));
        } else if list_ref.is_empty() {
            list_col = list_col.push(
                text(match self.active_tab {
                    ViewTab::Explore => "No tracks found. Try searching above.",
                    ViewTab::Queue => "Queue is empty. Click +Q on any track to add it.",
                })
                .size(14),
            );
        } else {
            for track in list_ref {
                let is_current = self.now_playing.as_ref().map(|t| &t.id) == Some(&track.id);
                let cover_widget: Element<'_, Message> = track
                    .cover_url
                    .as_ref()
                    .and_then(|u| self.cover_cache.get(u))
                    .map(|(h, _)| {
                        image(h.clone())
                            .width(46)
                            .height(46)
                            .content_fit(ContentFit::Cover)
                            .into()
                    })
                    .unwrap_or_else(|| {
                        container(text("♪").size(20))
                            .width(46)
                            .height(46)
                            .center_x(46)
                            .center_y(46)
                            .into()
                    });

                let subtitle = if track.album.is_empty() {
                    track.artists.clone()
                } else {
                    format!("{} • {}", track.artists, track.album)
                };

                let dur = if track.duration_secs > 0 {
                    format_duration(track.duration_secs)
                } else {
                    "--:--".to_string()
                };

                let card = container(
                    row![
                        cover_widget,
                        column![
                            text(if is_current {
                                format!("> {}", track.title)
                            } else {
                                track.title.clone()
                            })
                            .size(15),
                            text(subtitle).size(12),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        text(dur).size(12),
                        button(text("Play"))
                            .padding([6, 10])
                            .on_press(Message::PlayTrack(track.clone())),
                        button(text("+Q"))
                            .padding([6, 9])
                            .on_press(Message::AddToQueue(track.clone())),
                        button(text("DL"))
                            .padding([6, 9])
                            .on_press(Message::DownloadTrack(track.clone())),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding(8)
                .style(move |theme: &Theme| {
                    let pal = theme.extended_palette();
                    container::Style {
                        background: Some(
                            if is_current {
                                pal.primary.weak.color
                            } else {
                                color!(0x191c22)
                            }
                            .into(),
                        ),
                        border: iced::Border {
                            radius: 8.0.into(),
                            width: 1.0,
                            color: if is_current {
                                pal.primary.base.color
                            } else {
                                color!(0x252932)
                            },
                        },
                        ..Default::default()
                    }
                });

                list_col = list_col.push(card);
            }
        }

        container(scrollable(list_col).height(Length::Fill))
            .width(Length::FillPortion(7))
            .height(Length::Fill)
            .padding(10)
            .style(|_| container::Style {
                background: Some(color!(0x14171c).into()),
                border: iced::Border {
                    radius: 10.0.into(),
                    width: 1.0,
                    color: color!(0x232730),
                },
                ..Default::default()
            })
            .into()
    }

    fn view_side_panel(&self) -> Element<'_, Message> {
        let mut panel = column![text("Now Playing").size(14)].spacing(10);

        if let Some(cur) = &self.now_playing {
            let big_cover: Element<'_, Message> = cur
                .cover_url
                .as_ref()
                .and_then(|u| self.cover_cache.get(u))
                .map(|(h, _)| {
                    image(h.clone())
                        .width(170)
                        .height(170)
                        .content_fit(ContentFit::Cover)
                        .into()
                })
                .unwrap_or_else(|| {
                    container(text("♪").size(48))
                        .width(170)
                        .height(170)
                        .center_x(170)
                        .center_y(170)
                        .into()
                });

            panel = panel
                .push(container(big_cover).center_x(Length::Fill))
                .push(text(&cur.title).size(16))
                .push(text(&cur.artists).size(13));
        } else {
            panel = panel.push(text("Nothing playing").size(15));
        }

        panel = panel.push(text("Lyrics").size(14));
        let lyrics_text = self
            .lyrics
            .as_deref()
            .unwrap_or("Select a track to load lyrics (if available).");
        panel = panel.push(scrollable(text(lyrics_text).size(13)).height(Length::FillPortion(2)));

        if !self.related.is_empty() {
            panel = panel.push(text("Related / Up Next").size(14));
            let mut rel_col = column![].spacing(4);
            for r in self.related.iter().take(6) {
                rel_col = rel_col.push(
                    button(text(format!("{} — {}", r.title, r.artists)).size(12))
                        .padding([5, 8])
                        .width(Length::Fill)
                        .on_press(Message::PlayTrack(r.clone())),
                );
            }
            panel = panel.push(scrollable(rel_col).height(Length::FillPortion(1)));
        }

        container(panel)
            .width(Length::FillPortion(3))
            .height(Length::Fill)
            .padding(12)
            .style(|_| container::Style {
                background: Some(color!(0x14171c).into()),
                border: iced::Border {
                    radius: 10.0.into(),
                    width: 1.0,
                    color: color!(0x232730),
                },
                ..Default::default()
            })
            .into()
    }

    fn view_player_bar(&self) -> Element<'_, Message> {
        let total = self
            .now_playing
            .as_ref()
            .map(|t| t.duration_secs as f32)
            .unwrap_or(0.0)
            .max(1.0);
        let cur_secs = self.player.elapsed_secs.min(total);

        let seek_bar = if self.player.backend == BackendKind::Mpv {
            slider(0.0..=total, cur_secs, Message::SeekChanged)
        } else {
            slider(0.0..=total, cur_secs, |_| Message::Tick)
        };

        let pause_label = if !self.player.is_playing {
            "Play"
        } else if self.player.is_paused {
            "Resume"
        } else {
            "Pause"
        };

        let controls = row![
            button(text("Prev"))
                .padding([6, 10])
                .on_press(Message::PlayPrev),
            button(text(pause_label))
                .padding([6, 14])
                .on_press(Message::TogglePause),
            button(text("Next"))
                .padding([6, 10])
                .on_press(Message::PlayNext),
            button(text("Stop"))
                .padding([6, 10])
                .on_press(Message::StopPlayback),
            text(format_duration(cur_secs as u32)).size(12),
            seek_bar.width(Length::Fill),
            text(format_duration(total as u32)).size(12),
            text(format!("Vol {}%", self.player.volume as u32)).size(12),
            slider(0.0..=100.0, self.player.volume, Message::VolumeChanged).width(100.0),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let info_row = row![
            text(&self.status_msg).size(12),
            space::horizontal(),
            text(format!(
                "Engine: {}{}",
                self.player.backend.label(),
                self.stream_source
                    .map(|s| format!(" | Stream: {s}"))
                    .unwrap_or_default()
            ))
            .size(12),
        ]
        .align_y(Alignment::Center);

        container(column![controls, info_row].spacing(6))
            .padding(10)
            .width(Length::Fill)
            .style(|_| container::Style {
                background: Some(color!(0x181b22).into()),
                border: iced::Border {
                    radius: 10.0.into(),
                    width: 1.0,
                    color: color!(0x2a2f3a),
                },
                ..Default::default()
            })
            .into()
    }
}

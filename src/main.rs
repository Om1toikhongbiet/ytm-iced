mod player;
mod ytm;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iced::theme::Palette;
use iced::widget::{
    button, column, container, image, row, scrollable, slider, space, text, text_input,
};
use iced::{Alignment, Color, ContentFit, Element, Length, Subscription, Task, Theme, color};

use player::{BackendKind, PlayerEngine, TickEvent};
use ytm::{
    LoadedPlaylist, ResolvedStream, SavedPlaylist, TrackExtras, TrackSummary, YtmClient,
    extract_accent_color, format_duration, load_saved_playlists, looks_like_playlist_input,
    save_playlists,
};

pub fn main() -> iced::Result {
    iced::application(YtmApp::boot, YtmApp::update, YtmApp::view)
        .title("YTM Iced")
        .theme(YtmApp::theme)
        .subscription(YtmApp::subscription)
        .window_size((1120.0, 720.0))
        .run()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewTab {
    Explore,
    Playlists,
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
    PlaylistInputChanged(String),
    LinkPlaylistSubmitted,
    OpenSavedPlaylist(String),
    PlaySavedPlaylist(String),
    RemoveSavedPlaylist(String),
    PlaylistLoaded {
        auto_play: bool,
        shuffle: bool,
        result: Result<LoadedPlaylist, String>,
    },
    CloseActivePlaylist,
    PlayAllPlaylist {
        shuffle: bool,
    },
    QueueAllPlaylist,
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
    playlist_input: String,
    active_tab: ViewTab,
    tracks: Vec<TrackSummary>,
    saved_playlists: Vec<SavedPlaylist>,
    active_playlist: Option<LoadedPlaylist>,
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
        let saved_playlists = load_saved_playlists();
        let backend_note = match player.backend {
            BackendKind::Mpv => "Ready (engine: mpv)".to_string(),
            BackendKind::Ffplay => {
                "Ready (engine: ffplay — install mpv for seeking)".to_string()
            }
            BackendKind::None => "Warning: install mpv or ffmpeg to play audio".to_string(),
        };

        let mut app = Self {
            client: client.clone(),
            player,
            search_input: String::new(),
            playlist_input: String::new(),
            active_tab: ViewTab::Explore,
            tracks: Vec::new(),
            saved_playlists,
            active_playlist: None,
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

        let mut tasks = vec![Task::perform(
            async move { client.load_home().await },
            Message::HomeLoaded,
        )];
        let urls: Vec<String> = app
            .saved_playlists
            .iter()
            .filter_map(|p| p.cover_url.clone())
            .collect();
        tasks.extend(app.queue_cover_urls(&urls, false));
        (app, Task::batch(tasks))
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
                if looks_like_playlist_input(&self.search_input) {
                    let input = self.search_input.clone();
                    self.playlist_input = input.clone();
                    return self.load_playlist_task(input, false, false);
                }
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
            Message::PlaylistInputChanged(val) => {
                self.playlist_input = val;
                Task::none()
            }
            Message::LinkPlaylistSubmitted => {
                let input = self.playlist_input.clone();
                self.load_playlist_task(input, false, false)
            }
            Message::OpenSavedPlaylist(id) => self.load_playlist_task(id, false, false),
            Message::PlaySavedPlaylist(id) => self.load_playlist_task(id, true, false),
            Message::RemoveSavedPlaylist(id) => {
                self.saved_playlists.retain(|p| p.id != id);
                if self
                    .active_playlist
                    .as_ref()
                    .map(|p| p.meta.id == id)
                    .unwrap_or(false)
                {
                    self.active_playlist = None;
                }
                match save_playlists(&self.saved_playlists) {
                    Ok(()) => self.status_msg = "Removed playlist".to_string(),
                    Err(e) => self.status_msg = e,
                }
                Task::none()
            }
            Message::PlaylistLoaded {
                auto_play,
                shuffle,
                result,
            } => {
                self.is_loading = false;
                match result {
                    Ok(loaded) => {
                        self.saved_playlists.retain(|p| p.id != loaded.meta.id);
                        self.saved_playlists.insert(0, loaded.meta.clone());
                        if let Err(e) = save_playlists(&self.saved_playlists) {
                            self.status_msg = e;
                        } else {
                            self.status_msg = format!(
                                "Loaded playlist \"{}\" ({} tracks)",
                                loaded.meta.name,
                                loaded.tracks.len()
                            );
                        }

                        let mut cover_tasks = self.queue_cover_fetches(&loaded.tracks, false);
                        if let Some(cu) = loaded.meta.cover_url.clone() {
                            cover_tasks.extend(self.queue_cover_urls(&[cu], false));
                        }

                        let tracks_to_play = if auto_play {
                            Some(loaded.tracks.clone())
                        } else {
                            None
                        };
                        self.active_playlist = Some(loaded);

                        if let Some(tracks) = tracks_to_play {
                            let play_task = self.play_track_list(tracks, shuffle);
                            cover_tasks.push(play_task);
                        }
                        Task::batch(cover_tasks)
                    }
                    Err(e) => {
                        self.status_msg = format!("Playlist error: {e}");
                        Task::none()
                    }
                }
            }
            Message::CloseActivePlaylist => {
                self.active_playlist = None;
                Task::none()
            }
            Message::PlayAllPlaylist { shuffle } => {
                if let Some(pl) = &self.active_playlist {
                    return self.play_track_list(pl.tracks.clone(), shuffle);
                }
                Task::none()
            }
            Message::QueueAllPlaylist => {
                if let Some(pl) = &self.active_playlist {
                    let count = pl.tracks.len();
                    self.queue.extend(pl.tracks.iter().cloned());
                    self.status_msg = format!("Added {count} tracks to queue");
                }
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

    fn load_playlist_task(
        &mut self,
        input: String,
        auto_play: bool,
        shuffle: bool,
    ) -> Task<Message> {
        self.is_loading = true;
        self.active_tab = ViewTab::Playlists;
        self.status_msg = "Loading playlist...".to_string();
        let client = self.client.clone();
        Task::perform(
            async move { client.load_playlist(input).await },
            move |result| Message::PlaylistLoaded {
                auto_play,
                shuffle,
                result,
            },
        )
    }

    fn play_track_list(&mut self, mut tracks: Vec<TrackSummary>, shuffle: bool) -> Task<Message> {
        if tracks.is_empty() {
            self.status_msg = "Playlist is empty.".to_string();
            return Task::none();
        }
        if shuffle && tracks.len() > 1 {
            shuffle_tracks(&mut tracks);
        }
        let first = tracks.remove(0);
        self.queue = tracks;
        self.start_playing(first, true)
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
        let urls: Vec<String> = list
            .iter()
            .take(25)
            .filter_map(|t| t.cover_url.clone())
            .collect();
        self.queue_cover_urls(&urls, is_now_playing)
    }

    fn queue_cover_urls(&mut self, urls: &[String], is_now_playing: bool) -> Vec<Task<Message>> {
        let mut tasks = Vec::new();
        for url in urls {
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
        tasks
    }

    fn view(&self) -> Element<'_, Message> {
        let top_bar = self.view_top_bar();
        let main_left = match self.active_tab {
            ViewTab::Playlists => self.view_playlists(),
            ViewTab::Explore | ViewTab::Queue => self.view_track_list(),
        };
        let main_area = row![main_left, self.view_side_panel()]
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
        let search_box = text_input(
            "Search songs or paste playlist URL...",
            &self.search_input,
        )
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
        .padding([8, 10])
        .on_press(Message::LoadHome);

        let playlists_btn = button(text(format!(
            "{}Playlists ({})",
            if self.active_tab == ViewTab::Playlists {
                "• "
            } else {
                ""
            },
            self.saved_playlists.len()
        )))
        .padding([8, 10])
        .on_press(Message::SelectTab(ViewTab::Playlists));

        let queue_btn = button(text(format!(
            "{}Queue ({})",
            if self.active_tab == ViewTab::Queue {
                "• "
            } else {
                ""
            },
            self.queue.len()
        )))
        .padding([8, 10])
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
            playlists_btn,
            queue_btn,
            video_btn,
            autoplay_btn,
            theme_btn,
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
    }

    fn view_track_card(&self, track: &TrackSummary) -> Element<'_, Message> {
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

        container(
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
        })
        .into()
    }

    fn view_track_list(&self) -> Element<'_, Message> {
        let list_ref = match self.active_tab {
            ViewTab::Queue => &self.queue,
            ViewTab::Explore | ViewTab::Playlists => &self.tracks,
        };

        let mut list_col = column![].spacing(6);

        if self.is_loading && list_ref.is_empty() {
            list_col = list_col.push(text("Loading YouTube Music...").size(15));
        } else if list_ref.is_empty() {
            list_col = list_col.push(
                text(match self.active_tab {
                    ViewTab::Queue => "Queue is empty. Click +Q on any track to add it.",
                    _ => "No tracks found. Try searching above.",
                })
                .size(14),
            );
        } else {
            for track in list_ref {
                list_col = list_col.push(self.view_track_card(track));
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

    fn view_playlists(&self) -> Element<'_, Message> {
        let content: Element<'_, Message> = if let Some(pl) = &self.active_playlist {
            let header = row![
                button(text("Back"))
                    .padding([6, 10])
                    .on_press(Message::CloseActivePlaylist),
                column![
                    text(&pl.meta.name).size(16),
                    text(format!("{} tracks • {}", pl.tracks.len(), pl.meta.id)).size(12),
                ]
                .spacing(2)
                .width(Length::Fill),
                button(text("Play All"))
                    .padding([6, 12])
                    .on_press(Message::PlayAllPlaylist { shuffle: false }),
                button(text("Shuffle"))
                    .padding([6, 12])
                    .on_press(Message::PlayAllPlaylist { shuffle: true }),
                button(text("+Queue All"))
                    .padding([6, 10])
                    .on_press(Message::QueueAllPlaylist),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            let mut list_col = column![].spacing(6);
            for track in &pl.tracks {
                list_col = list_col.push(self.view_track_card(track));
            }

            column![header, scrollable(list_col).height(Length::Fill)]
                .spacing(10)
                .into()
        } else {
            let link_bar = row![
                text_input(
                    "Paste YouTube / YouTube Music playlist URL or ID (PL..., OLAK5uy_..., MPREb_...)...",
                    &self.playlist_input,
                )
                .on_input(Message::PlaylistInputChanged)
                .on_submit(Message::LinkPlaylistSubmitted)
                .padding(9)
                .width(Length::Fill),
                button(text("Link Playlist"))
                    .padding([9, 14])
                    .on_press(Message::LinkPlaylistSubmitted),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            let mut list_col = column![].spacing(6);
            if self.is_loading {
                list_col = list_col.push(text("Fetching playlist tracks...").size(14));
            }
            if self.saved_playlists.is_empty() {
                list_col = list_col.push(
                    text("No linked playlists yet. Paste a public/unlisted YouTube Music playlist URL above.")
                        .size(14),
                );
            } else {
                for pl in &self.saved_playlists {
                    let cover_widget: Element<'_, Message> = pl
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
                            container(text("PL").size(14))
                                .width(46)
                                .height(46)
                                .center_x(46)
                                .center_y(46)
                                .into()
                        });

                    let card = container(
                        row![
                            cover_widget,
                            column![
                                text(&pl.name).size(15),
                                text(format!("{} tracks • {}", pl.track_count, pl.id)).size(12),
                            ]
                            .spacing(2)
                            .width(Length::Fill),
                            button(text("Open"))
                                .padding([6, 10])
                                .on_press(Message::OpenSavedPlaylist(pl.id.clone())),
                            button(text("Play All"))
                                .padding([6, 10])
                                .on_press(Message::PlaySavedPlaylist(pl.id.clone())),
                            button(text("Remove"))
                                .padding([6, 10])
                                .on_press(Message::RemoveSavedPlaylist(pl.id.clone())),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .padding(8)
                    .style(|_| container::Style {
                        background: Some(color!(0x191c22).into()),
                        border: iced::Border {
                            radius: 8.0.into(),
                            width: 1.0,
                            color: color!(0x252932),
                        },
                        ..Default::default()
                    });

                    list_col = list_col.push(card);
                }
            }

            column![link_bar, scrollable(list_col).height(Length::Fill)]
                .spacing(10)
                .into()
        };

        container(content)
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

fn shuffle_tracks(tracks: &mut [TrackSummary]) {
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15);
    if seed == 0 {
        seed = 0x9e37_79b9_7f4a_7c15;
    }
    for i in (1..tracks.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let j = (seed as usize) % (i + 1);
        tracks.swap(i, j);
    }
}

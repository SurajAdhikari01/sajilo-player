//! What the app does with an `Action`, and moving between screens.

use super::{
    Action, Command, Instant, PlayerAction, SajiloApp, Screen, Snapshot, detail, egui, launch,
    launch_for_show, library, local_key_matches, next_episode, player_view, playing_title_id,
    settings, sleep, subtitle_query_for, theme, watch_view,
};

impl SajiloApp {
    pub(super) fn send(&mut self, command: Command) {
        let starts_video = match &command {
            Command::FindStreams(request) => request.auto_play,
            Command::PlayStream { .. } | Command::Play { .. } | Command::PlayFile { .. } => true,
            _ => false,
        };
        if starts_video {
            self.last_launch = Some(command.clone());
        }
        if let Err(e) = self.commands.try_send(command) {
            self.toast = Some((format!("Sajilo is busy, try again ({e})"), Instant::now()));
        }
    }

    /// Starts the last video again after it failed: reloads its download first if
    /// that is what failed, then asks for it as before. The controller resumes
    /// from the saved position.
    pub(super) fn retry_launch(&mut self, snap: &Snapshot) {
        let Some(command) = self.last_launch.clone() else {
            return;
        };
        if let Command::Play { show, .. } = &command
            && snap
                .shows
                .iter()
                .any(|s| &s.id == show && s.load_error.is_some())
        {
            self.send(Command::RetryLoad(show.clone()));
        }
        if let Some(launch) = &mut self.launching {
            launch.restart(snap);
        }
        if let Some(video) = &mut self.video {
            video.clear();
        }
        self.awaiting_play = Some(Instant::now());
        self.send(command);
    }

    /// Shows the loading screen of a start. One already up for the same video
    /// (its details had to load first) goes on instead of beginning again.
    fn launch(&mut self, new: launch::Launch) {
        if !self
            .launching
            .as_ref()
            .is_some_and(|old| !old.shown() && old.same_video(&new))
        {
            self.launching = Some(new);
        }
    }

    pub(super) fn apply(&mut self, ctx: &egui::Context, snap: &Snapshot, action: Action) {
        match action {
            Action::Home => self.go(Screen::Home),
            Action::Open(id) => self.open_show(snap, &id),
            Action::OpenAndPlay(id) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                let episode = snap.shows.iter().find(|s| s.id == id).and_then(|s| {
                    theme::next_episode(s)
                        .or_else(|| s.episodes.first())
                        .map(|e| e.file_id)
                });
                if let Some(l) = launch_for_show(snap, &id, episode) {
                    self.launching = Some(l);
                }
                if let Some(file_id) = episode {
                    self.send(Command::Play {
                        show: id.clone(),
                        file_id,
                    });
                }
                self.visit(Screen::Title(id));
                self.season = None;
            }
            Action::Video(PlayerAction::Close) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                self.launching = None;
                self.quick_play = None;
                self.awaiting_play = None;
                self.set_fullscreen(ctx, false);
                self.send(Command::ChooseStream);
                self.send(Command::StopPlayback);
            }
            Action::Video(PlayerAction::TogglePip) => {
                self.toggle_mini_player(ctx, snap);
            }
            // Full screen steps back to the page; the page steps back to the one
            // before it and the video carries on in the mini player.
            Action::Video(PlayerAction::Back) => {
                if self.popped.is_some() {
                    self.end_pop_out(ctx);
                } else if self.fullscreen {
                    self.set_fullscreen(ctx, false);
                } else if self.launching.is_some() {
                    self.leave_launch();
                } else {
                    self.back_or_home();
                }
            }
            Action::Video(PlayerAction::ToggleFullscreen) => {
                self.set_fullscreen(ctx, !self.fullscreen);
            }
            Action::Video(PlayerAction::TogglePopOut) => self.toggle_pop_out(ctx),
            Action::Video(PlayerAction::SetSleepTimer(choice)) => {
                self.sleep = match choice {
                    player_view::SleepChoice::Off => sleep::SleepTimer::Off,
                    player_view::SleepChoice::Minutes(m) => {
                        sleep::SleepTimer::minutes(m, Instant::now())
                    }
                    player_view::SleepChoice::EndOfVideo => sleep::SleepTimer::EndOfVideo,
                };
            }
            Action::Video(PlayerAction::SetIntroMarker(intro)) => {
                if let Some(title) = playing_title_id(snap) {
                    self.send(Command::SetIntroMarker { title, intro });
                }
            }
            Action::Video(PlayerAction::SearchSubtitles) => {
                let query = subtitle_query_for(snap);
                self.send(Command::SearchSubtitles(query.clone()));
                self.subtitle_query = Some(query);
            }
            Action::Video(PlayerAction::SyncSubtitles) => {
                self.send(Command::SyncSubtitles);
            }
            Action::Video(PlayerAction::MakeSubtitles(output)) => {
                self.send(Command::MakeSubtitles(output));
            }
            Action::Video(PlayerAction::KeepOutputDelay(keep)) => {
                self.send(Command::KeepOutputDelay(keep));
            }
            Action::Video(PlayerAction::SetCatchUp(on)) => {
                let mut settings = (*snap.settings).clone();
                settings.catch_up_subtitles = on;
                self.send(Command::UpdateSettings(settings));
            }
            Action::Video(PlayerAction::SetLearning(learning)) => {
                self.send(Command::SetLearning(learning));
            }
            Action::Video(PlayerAction::LookUpWord(word, line, language)) => {
                self.send(Command::LookUpWord {
                    word,
                    line,
                    language,
                });
            }
            Action::Video(PlayerAction::CloseLookup) => self.send(Command::CloseLookup),
            Action::Video(PlayerAction::KeepWord) => self.send(Command::KeepWord),
            Action::Video(PlayerAction::ForgetWord(word)) => {
                self.send(Command::ForgetWord(word));
            }
            Action::Video(PlayerAction::FindEpisode { season, episode }) => {
                let playing = snap
                    .now_playing
                    .as_ref()
                    .and_then(|(id, _)| snap.shows.iter().find(|s| &s.id == id));
                if let Some((show, file_id)) =
                    playing.and_then(|s| super::queue::copy_of(snap, s, (season, episode), false))
                {
                    self.apply(ctx, snap, Action::Play { show, file_id });
                    return;
                }
                let title = snap.detail.title.as_ref().filter(|t| {
                    snap.now_playing.as_ref().is_some_and(|(show, _)| {
                        snap.shows
                            .iter()
                            .any(|s| &s.id == show && s.title_id.as_ref() == Some(&t.id))
                    })
                });
                if let Some(title) = title {
                    let request = torrent::controller::StreamRequest {
                        title: title.clone(),
                        video_key: torrent::library::episode_key(season, episode),
                        auto_play: true,
                    };
                    let play = Action::Send(Command::FindStreams(Box::new(request)));
                    self.apply(ctx, snap, play);
                }
            }
            Action::Video(PlayerAction::PlayEpisode(file_id)) => {
                if let Some((show, _)) = &snap.now_playing {
                    self.send(Command::Play {
                        show: show.clone(),
                        file_id,
                    });
                }
            }
            Action::Video(PlayerAction::SetLook { look, own }) => {
                let title = if own { playing_title_id(snap) } else { None };
                if own && title.is_none() {
                    return;
                }
                self.send(Command::SetLook { title, look });
            }
            Action::Video(PlayerAction::SetSubtitleStyle { style, own }) => {
                let title = if own { playing_title_id(snap) } else { None };
                if own && title.is_none() {
                    return;
                }
                self.send(Command::SetSubtitleStyle { title, style });
            }
            Action::Video(PlayerAction::NextEpisode) => {
                if let Some(title) = &snap.shuffling {
                    self.send(Command::Shuffle(title.clone()));
                } else if let Some((show, file_id)) = next_episode(snap) {
                    self.send(Command::Play { show, file_id });
                }
            }
            Action::Video(PlayerAction::Expand) => {
                if let Some((show, _)) = &snap.now_playing {
                    self.visit(Screen::Title(show.clone()));
                } else if let Some((title, _)) = &snap.now_playing_direct {
                    self.visit(Screen::Title(title.clone()));
                } else if snap.now_playing_live.is_some() {
                    self.go(Screen::Tv);
                }
            }
            Action::Video(PlayerAction::PlayChannel(id)) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                self.send(Command::PlayChannel(id));
            }
            Action::Video(PlayerAction::OpenPhone) => self.send(Command::OpenPhoneLibrary),
            Action::Video(PlayerAction::DiscoverCastDevices) => {
                self.send(Command::DiscoverCastDevices);
            }
            Action::Video(PlayerAction::CastToDevice(udn)) => {
                self.send(Command::CastToDevice(udn));
            }
            Action::Video(PlayerAction::CastControl(action)) => {
                self.send(Command::CastControl(action));
            }
            Action::Video(PlayerAction::StopCast) => {
                self.send(Command::StopCast);
            }
            Action::Video(PlayerAction::WatchHereToo) => {
                self.send(Command::WatchHereToo);
            }
            Action::Video(PlayerAction::Pace(choice)) => {
                self.send(Command::ChoosePace(choice));
            }
            Action::Video(PlayerAction::PlayLighter) => {
                let offer = snap.pace.as_ref().and_then(|p| p.lighter.clone());
                if let Some((request, candidate)) = offer.map(|both| *both) {
                    let play = Action::PlayStream {
                        request: Box::new(request),
                        candidate: Box::new(candidate),
                    };
                    self.apply(ctx, snap, play);
                }
            }
            // The watch page opens its own episode panel; nothing reaches here.
            Action::Video(PlayerAction::ToggleEpisodePanel) => {}
            Action::Video(PlayerAction::SwitchSource) => {
                if let Screen::Title(id) = &self.screen {
                    let open_id = egui::Id::NULL.with(("watch-drawer-open", id));
                    let tab_id = egui::Id::NULL.with(("watch-drawer-tab", id));
                    ctx.data_mut(|d| {
                        d.insert_temp(open_id, true);
                        d.insert_temp(tab_id, watch_view::DrawerTab::Streams);
                    });
                }
            }
            Action::Play { show, file_id } => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                if let Some(l) = launch_for_show(snap, &show, Some(file_id)) {
                    self.launch(l);
                    // Straight to the player, where the loading screen shows.
                    self.visit(Screen::Title(show.clone()));
                    self.season = None;
                }
                self.awaiting_play = Some(Instant::now());
                self.send(Command::Play { show, file_id });
            }
            Action::SetWatched {
                show,
                file_id,
                watched,
            } => self.send(Command::SetWatched {
                show,
                file_id,
                watched,
            }),
            Action::DeleteEpisode { show, file_id } => {
                self.send(Command::DeleteEpisode { show, file_id });
            }
            Action::ConfirmRemove(id) => self.confirm_remove = Some(id),
            Action::SetShowLookahead { show, lookahead } => {
                self.send(Command::SetShowLookahead { show, lookahead });
            }
            Action::Send(command) => {
                // A click that plays the best stream opens the video's page
                // once it starts, like picking one from the list does.
                if let Command::FindStreams(r) = &command
                    && r.auto_play
                {
                    if let Some(video) = &mut self.video {
                        video.clear();
                    }
                    self.awaiting_play = Some(Instant::now());
                    self.launch(launch::Launch::new(&r.title, &r.video_key, snap));
                    self.go(Screen::Title(r.title.id.clone()));
                } else if matches!(command, Command::PlayChannel(_) | Command::StopPlayback)
                    && let Some(video) = &mut self.video
                {
                    video.clear();
                }
                self.send(command);
            }
            Action::OpenLibraryTitle(id) => self.open_library_title(snap, &id, None),
            Action::OpenEpisode { title, key } => {
                self.open_library_title(snap, &title, Some(key));
            }
            Action::PlayFile { title, key } => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                if let Some(view) = snap.titles.iter().find(|t| t.id == title) {
                    let known = snap.detail.title.clone().filter(|t| t.id == title);
                    let of = known.unwrap_or_else(|| library::card_of(view).to_title());
                    self.launch(launch::Launch::new(&of, &key, snap));
                }
                self.awaiting_play = Some(Instant::now());
                self.go(Screen::Title(title.clone()));
                self.send(Command::PlayFile { title, key });
            }
            Action::Shuffle(id) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                self.send(Command::Shuffle(id.clone()));
                if let Some(download) = snap
                    .titles
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.download.clone())
                {
                    self.visit(Screen::Title(download));
                    self.season = None;
                }
            }
            Action::ResumeTitle(id) => {
                let Some(view) = snap.titles.iter().find(|t| t.id == id) else {
                    return;
                };
                let key = view.up_next.as_ref().map(|n| n.key.clone());
                if let Some(key) = key.clone().filter(|k| view.file_keys.contains(k)) {
                    self.apply(ctx, snap, Action::PlayFile { title: id, key });
                    return;
                }
                let local = key.as_deref().and_then(|key| {
                    let show = snap
                        .shows
                        .iter()
                        .find(|s| Some(&s.id) == view.download.as_ref())?;
                    show.episodes
                        .iter()
                        .find(|e| local_key_matches(e, key, show))
                        .filter(|e| !e.deleted)
                        .map(|e| (show.id.clone(), e.file_id))
                });
                if let Some((show, file_id)) = local {
                    if let Some(video) = &mut self.video {
                        video.clear();
                    }
                    if let Some(l) = launch_for_show(snap, &show, Some(file_id)) {
                        self.launching = Some(l);
                    }
                    self.send(Command::Play {
                        show: show.clone(),
                        file_id,
                    });
                    self.visit(Screen::Title(show));
                    self.season = None;
                } else if let Some(key) = key {
                    // Straight to the player: the title's details load behind
                    // the launch screen, then it plays from disk if a copy is
                    // there and streams otherwise (see `take_pending_resume`).
                    let card = library::card_of(view);
                    let title = card.to_title();
                    if let Some(video) = &mut self.video {
                        video.clear();
                    }
                    self.launching = Some(launch::Launch::new(&title, &key, snap));
                    self.resume_pending = Some((id.clone(), key));
                    self.go(Screen::Title(id));
                    self.awaiting_play = Some(Instant::now());
                    self.send(Command::OpenTitle(Box::new(card)));
                } else {
                    self.open_library_title(snap, &id, None);
                }
            }
            Action::QuickPlay(card) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                let title = card.to_title();
                let series = title.kind == torrent::library::TitleKind::Series;
                let known_next = snap
                    .titles
                    .iter()
                    .find(|t| t.id == title.id)
                    .and_then(|t| t.up_next.as_ref())
                    .map(|n| n.key.clone());
                let key = known_next.clone().unwrap_or_else(|| {
                    if series {
                        torrent::library::episode_key(1, 1)
                    } else {
                        torrent::library::MOVIE_KEY.to_owned()
                    }
                });
                self.launching = Some(launch::Launch::new(&title, &key, snap));
                self.go(Screen::Title(title.id.clone()));
                // Look for streams now, while the details load alongside: a new
                // series almost always starts at S01E01, and is checked (and
                // corrected) once its episode list arrives.
                if series && known_next.is_none() {
                    self.quick_play = Some(card.id.clone());
                }
                self.send(Command::OpenTitle(card));
                self.awaiting_play = Some(Instant::now());
                self.send(Command::FindStreams(Box::new(
                    torrent::controller::StreamRequest {
                        title,
                        video_key: key,
                        auto_play: true,
                    },
                )));
            }
            Action::OpenSettings(query) => {
                settings::search_for(ctx, &query);
                self.go(Screen::Settings);
            }
            Action::OpenGenre(name) => {
                self.go(Screen::Genre(name.clone()));
                self.send(Command::OpenGenre(name));
            }
            Action::Peek(card) => {
                self.remember_card(&card);
                self.send(Command::PrewarmTitle(card.clone()));
                self.send(Command::OpenTitle(card.clone()));
                self.peek = Some(*card);
            }
            Action::OpenTitle(card) => {
                self.visit(Screen::Detail(card.id.clone()));
                self.remember_card(&card);
                self.send(Command::PrewarmTitle(card.clone()));
                self.send(Command::OpenTitle(card));
            }
            Action::SearchTitles(query) => {
                self.title_search.query.clone_from(&query);
                self.go(Screen::Search);
                self.send(Command::SearchTitles(query));
            }
            Action::PlayStream { request, candidate } => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                self.awaiting_play = Some(Instant::now());
                self.launching = Some(launch::Launch::new(
                    &request.title,
                    &request.video_key,
                    snap,
                ));
                self.go(Screen::Title(request.title.id.clone()));
                self.send(Command::PlayStream { request, candidate });
            }
            Action::UpdateSettings(settings) => self.send(Command::UpdateSettings(settings)),
            Action::ToggleAppearance => self.toggle_appearance(snap),
            Action::Go(screen) => self.go(screen),
            Action::RefreshNetworkInterfaces => self.send(Command::RefreshNetworkInterfaces),
            Action::CheckIpLeak => self.send(Command::CheckIpLeak),
            Action::RetryLaunch => self.retry_launch(snap),
            Action::ClearLaunch => {
                if let Some(l) = self.launching.take() {
                    super::stats::record_first_frame(ctx, l.waited());
                }
                self.quick_play = None;
            }
        }
    }

    /// Opens a library title on its download's page when that is loaded, else on
    /// its title page (where streams are found), focused on `key` when given.
    /// Once the page of a title Resume was pressed for has loaded, how to play
    /// it: from disk when a torrent or file holds it, else the best stream.
    pub(super) fn take_pending_resume(&mut self, snap: &Snapshot) -> Option<Action> {
        let (id, key) = self.resume_pending.as_ref()?;
        if !matches!(&self.screen, Screen::Title(open) | Screen::Detail(open) if open == id) {
            // The viewer went elsewhere meanwhile: don't start anything.
            self.resume_pending = None;
            return None;
        }
        let detail = &snap.detail;
        if detail.id != *id || detail.loading {
            return None;
        }
        let action = if let Some(video) = detail.local.iter().find(|v| &v.key == key) {
            if video.file {
                Action::PlayFile {
                    title: id.clone(),
                    key: key.clone(),
                }
            } else {
                Action::Play {
                    show: video.show.clone(),
                    file_id: video.file_id,
                }
            }
        } else {
            let title = detail.title.clone()?;
            Action::Send(Command::FindStreams(Box::new(
                torrent::controller::StreamRequest {
                    title,
                    video_key: key.clone(),
                    auto_play: true,
                },
            )))
        };
        self.resume_pending = None;
        Some(action)
    }

    pub(super) fn open_library_title(&mut self, snap: &Snapshot, id: &str, key: Option<String>) {
        let Some(view) = snap.titles.iter().find(|t| t.id == id) else {
            return;
        };
        self.detail_focus = key.map(|k| (id.to_owned(), k));
        self.visit(Screen::Detail(id.to_owned()));
        let card = library::card_of(view);
        self.remember_card(&card);
        self.send(Command::OpenTitle(Box::new(card)));
    }

    /// Opens a download: on its title's page, like every title, unless it is
    /// playing (its page holds the player) or matches no title.
    pub(super) fn open_show(&mut self, snap: &Snapshot, id: &str) {
        let playing = snap
            .now_playing
            .as_ref()
            .is_some_and(|(show, _)| show == id);
        let title = snap
            .shows
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.title_id.as_deref())
            .filter(|t| snap.titles.iter().any(|v| &v.id == t));
        match title {
            Some(title) if !playing => {
                let title = title.to_owned();
                self.open_library_title(snap, &title, None);
            }
            _ => {
                self.visit(Screen::Title(id.to_owned()));
                self.season = None;
            }
        }
    }

    pub(super) fn add_link(&mut self, link: &str) {
        let link = link.trim().to_owned();
        if !link.is_empty() {
            self.send(Command::Add(link));
            self.add_open = false;
            self.visit(Screen::Home);
        }
    }

    pub(super) fn add_dropped_files(&mut self, ctx: &egui::Context) {
        for file in ctx.input(|i| i.raw.dropped_files.clone()) {
            let path = file.path();
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
            {
                self.add_link(&path.to_string_lossy());
            } else {
                self.toast = Some((
                    format!("{} is not a .torrent file", path.display()),
                    Instant::now(),
                ));
            }
        }
    }

    pub(super) fn go(&mut self, screen: Screen) {
        if self.screen == Screen::Search
            && !matches!(
                screen,
                Screen::Search | Screen::Detail(_) | Screen::Title(_)
            )
        {
            self.send(Command::ClearPrewarms);
        }
        self.visit(screen.clone());
        self.enter_screen(screen);
    }

    /// Shows a page and remembers the one before it, for Back.
    pub(super) fn visit(&mut self, screen: Screen) {
        if self.screen != screen {
            let left = std::mem::replace(&mut self.screen, screen);
            self.history.leave(left);
        }
    }

    /// Whether a page visited before can still be shown: the player's page only
    /// while its video plays, or when it has no title page to stand in for it.
    pub(super) fn still_there(snap: &Snapshot, screen: &Screen) -> bool {
        let Screen::Title(id) = screen else {
            return true;
        };
        super::plays_on(snap, id)
            || snap
                .shows
                .iter()
                .any(|s| &s.id == id && s.title_id.is_none())
    }

    pub(super) fn go_back(&mut self) {
        let snap = std::sync::Arc::clone(&self.snapshot.borrow());
        let there = |s: &Screen| Self::still_there(&snap, s);
        if let Some(screen) = self.history.back(&self.screen, there) {
            self.return_to(&snap, screen);
        }
    }

    pub(super) fn go_forward(&mut self) {
        let snap = std::sync::Arc::clone(&self.snapshot.borrow());
        let there = |s: &Screen| Self::still_there(&snap, s);
        if let Some(screen) = self.history.forward(&self.screen, there) {
            self.return_to(&snap, screen);
        }
    }

    /// Goes back to the page before, or Home when there is none.
    pub(super) fn back_or_home(&mut self) {
        let snap = std::sync::Arc::clone(&self.snapshot.borrow());
        if self
            .history
            .can_go_back(&self.screen, |s| Self::still_there(&snap, s))
        {
            self.go_back();
        } else {
            self.go(Screen::Home);
        }
    }

    /// Stops a video that is still loading, and leaves the player's page for the
    /// one it was started from.
    pub(super) fn leave_launch(&mut self) {
        self.cancel_launch();
        if matches!(self.screen, Screen::Title(_)) {
            self.back_or_home();
        }
    }

    /// Shows a page visited before. A title's details are asked for again when
    /// another title was opened since.
    fn return_to(&mut self, snap: &Snapshot, screen: Screen) {
        if let Screen::Detail(id) = &screen
            && &snap.detail.id != id
            && let Some(card) = self.opened.iter().find(|c| &c.id == id)
        {
            self.send(Command::OpenTitle(Box::new(card.clone())));
        }
        self.enter_screen(screen);
    }

    /// The details panel over the page, and what is chosen in it.
    pub(super) fn show_peek(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(card) = self.peek.take() else {
            return;
        };
        let mut actions = Vec::new();
        if detail::peek(ctx, snap, &card, &mut actions) {
            self.peek = Some(card);
        }
        for action in actions {
            self.apply(ctx, snap, action);
        }
    }

    /// Keeps what opened a title, so Back can open it again.
    fn remember_card(&mut self, card: &torrent::discovery::TitleCard) {
        const KEPT: usize = 32;
        self.opened.retain(|c| c.id != card.id);
        self.opened.push(card.clone());
        if self.opened.len() > KEPT {
            self.opened.remove(0);
        }
    }

    pub(super) fn enter_screen(&mut self, screen: Screen) {
        if matches!(screen, Screen::Home | Screen::Series | Screen::Movies) {
            // Home's browse rows; loaded once, so this is cheap when they are.
            self.send(Command::LoadDiscover);
        } else if screen == Screen::Tv {
            self.send(Command::LoadIptv { refresh: false });
        } else if screen == Screen::Review {
            self.send(Command::Review(None));
        }
        // Settings edits a copy that is sent on every change, and dropped on leaving.
        self.settings_draft =
            (screen == Screen::Settings).then(|| (*self.snapshot.borrow().settings).clone());
        self.screen = screen;
    }
}

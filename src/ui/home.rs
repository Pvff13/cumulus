//! Home: SoundCloud's personalised home page (your mixes, Daily Drops,
//! stations, recommended albums...) as rows of tiles, in SoundCloud's order.

use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Align, Color32, CursorIcon, Layout, RichText, Sense, Stroke, vec2};

use super::library::PlaylistView;
use super::rows::{self, TrackAction};
use super::theme::{accent, hover, muted};
use super::{App, Msg, Page, status_line};
use crate::api::models::{HomeItem, Page as ApiPage, Playlist, Selection, SystemPlaylist, Track, TrackLike};
use crate::api::{Api, ApiError, client};
use crate::cache::meta;
use crate::player::QueueItem;

const TILE: f32 = 150.0;

#[derive(Default)]
pub struct HomeState {
    pub sections: Vec<Selection>,
    /// What you actually played recently (shown as "Recently Played").
    pub history: Vec<Arc<Track>>,
    /// Playlists, albums and mixes you played recently.
    pub continue_items: Vec<HomeItem>,
    /// New uploads (not reposts) from people you follow, newest first.
    pub fresh: Vec<Arc<Track>>,
    pub loading: bool,
    pub error: Option<String>,
    pub started: bool,
    pub from_cache: bool,
    /// Cumulus's own mixes, from your listening in Cumulus.
    pub own: Vec<SystemPlaylist>,
    /// The Daily / Weekly / Monthly mixes: key -> (period, track ids).
    pub periodic: std::collections::HashMap<String, (u64, Vec<u64>)>,
    /// A background build of the periodic mixes is running.
    pub building: bool,
}

/// A Cumulus mix with this name, built from these songs.
fn own_mix(key: &str, title: &str, about: &str, ids: Vec<u64>, artwork: Option<String>) -> SystemPlaylist {
    SystemPlaylist {
        urn: format!("cumulus:mix:{key}"),
        title: title.into(),
        short_description: Some(about.into()),
        description: None,
        artwork_url: artwork,
        calculated_artwork_url: None,
        permalink_url: String::new(),
        tracks: ids.into_iter().map(|id| crate::api::models::PlaylistEntry::Stub { id }).collect(),
    }
}

/// Mixes need a few songs to be worth showing.
const MIN_MIX: usize = 5;

fn mixes_file() -> std::path::PathBuf {
    crate::paths::data_dir().join("own-mixes.json")
}

/// The mixes that are rebuilt every day, week and month: (key, title, about,
/// listening window in days for picking seed songs, seed songs, length).
const PERIODIC: [(&str, &str, &str, u64, usize, usize); 3] = [
    ("daily", "Cumulus Daily", "Like what you've played the last few days, new every day", 3, 4, 40),
    ("weekly", "Cumulus Weekly", "From your week's listening, new every Monday", 7, 5, 50),
    ("monthly", "Cumulus Monthly", "From your month's listening, new on the 1st", 30, 6, 60),
];

/// Which day / week / month it is, as a number that changes when the mix
/// should be rebuilt.
fn period(key: &str) -> u64 {
    let day = crate::listens::today();
    match key {
        // 1970-01-01 was a Thursday: +3 makes weeks start on Monday.
        "weekly" => (day + 3) / 7,
        "monthly" => {
            let (y, m) = crate::listens::year_month(day);
            y * 12 + m
        }
        _ => day,
    }
}

enum HomeAction {
    OpenMix(SystemPlaylist),
    PlayMix(SystemPlaylist),
    /// Pause/resume the mix that's already playing.
    TogglePlay,
    OpenPlaylist(Arc<Playlist>),
    /// Play the recently-played list from this position.
    PlayHistory(usize),
    /// Play the fresh-drops list from this position.
    PlayFresh(usize),
    Track(TrackAction, Arc<Track>),
}

/// Your personal mixes and "Made for you" (Daily Drops) first; everything
/// else keeps SoundCloud's order.
/// Playlists/albums/mixes played recently ("Continue listening").
fn fetch_continue(api: &Api) -> Result<Vec<HomeItem>, ApiError> {
    /// Each entry wraps the playlist or mix that was played.
    #[derive(serde::Deserialize)]
    struct Context {
        #[serde(default)]
        playlist: Option<Playlist>,
        #[serde(default)]
        system_playlist: Option<SystemPlaylist>,
    }
    let page: ApiPage<Context> = api.get("/me/play-history/contexts?limit=12")?;
    let mut seen = std::collections::HashSet::new();
    Ok(page
        .collection
        .into_iter()
        .filter_map(|c| c.system_playlist.map(HomeItem::Mix).or(c.playlist.map(HomeItem::Playlist)))
        .filter(|it| match it {
            HomeItem::Mix(m) => seen.insert(m.urn.clone()),
            HomeItem::Playlist(p) => seen.insert(p.id.to_string()),
            HomeItem::Other => false,
        })
        .collect())
}

/// "Fresh drops": tracks people you follow uploaded in the last two weeks.
fn fetch_fresh(api: &Api) -> Result<Vec<Arc<Track>>, ApiError> {
    let page: ApiPage<crate::api::models::Activity> = api.get("/stream?limit=100")?;
    let today = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64 / 86_400);
    let mut seen = std::collections::HashSet::new();
    Ok(page
        .collection
        .into_iter()
        .filter(|a| a.kind == "track") // not "track-repost"
        .filter_map(|a| a.track)
        .filter(|t| {
            let date = t.created_at.as_deref().or(t.display_date.as_deref());
            date.and_then(crate::listens::day_of).is_some_and(|d| today - d <= 14)
        })
        .filter(|t| seen.insert(t.id))
        .take(20)
        .map(Arc::new)
        .collect())
}

/// Recently played tracks, newest first, each listed once.
fn fetch_history(api: &Api) -> Result<Vec<Arc<Track>>, ApiError> {
    let page: ApiPage<TrackLike> = api.get(&Api::play_history_url())?;
    let mut seen = std::collections::HashSet::new();
    Ok(page
        .collection
        .into_iter()
        .filter_map(|h| h.track)
        .filter(|t| seen.insert(t.id))
        .map(Arc::new)
        .collect())
}

fn parse(body: &str) -> Result<Vec<Selection>, ApiError> {
    let page: ApiPage<Selection> = client::parse(body)?;
    let mut sections = page.collection;
    // SoundCloud sometimes repeats the same tile many times in a row.
    for s in &mut sections {
        let mut seen = std::collections::HashSet::new();
        s.items.collection.retain(|it| match it {
            HomeItem::Mix(m) => seen.insert(m.urn.clone()),
            HomeItem::Playlist(p) => seen.insert(p.id.to_string()),
            HomeItem::Other => false,
        });
    }
    let rank = |s: &Selection| match () {
        _ if s.urn.contains(":your-moods") => 0,
        _ if s.urn.contains(":made-for-you") => 1,
        _ => 2,
    };
    sections.sort_by_key(rank);
    Ok(sections)
}

impl App {
    /// Rebuilds Cumulus's own mixes: Daily / Weekly / Monthly (similar
    /// songs, built in the background when a new day, week or month starts)
    /// and On Repeat / Rediscover (straight from your listening).
    pub(super) fn refresh_own_mixes(&mut self) {
        let now = crate::listens::now();
        let art = |ids: &[u64]| ids.iter().find_map(|id| self.listens.tracks.get(id).and_then(|p| p.artwork.clone()));
        if self.home.periodic.is_empty() {
            if let Some(saved) = std::fs::read_to_string(mixes_file()).ok().and_then(|t| serde_json::from_str(&t).ok()) {
                self.home.periodic = saved;
            }
        }
        let mut own = Vec::new();
        let mut stale = Vec::new();
        for (key, title, about, ..) in PERIODIC {
            match self.home.periodic.get(key) {
                Some((p, ids)) if *p == period(key) => {
                    if ids.len() >= MIN_MIX {
                        own.push(own_mix(key, title, about, ids.clone(), art(ids)));
                    }
                }
                _ => stale.push(key),
            }
        }
        let repeat = self.listens.on_repeat(now);
        if repeat.len() >= MIN_MIX {
            let a = art(&repeat);
            own.push(own_mix("on-repeat", "On Repeat", "What you've played most this month", repeat, a));
        }
        let old = self.listens.rediscover(now);
        if old.len() >= MIN_MIX {
            let a = art(&old);
            own.push(own_mix("rediscover", "Rediscover", "Old favourites you haven't played in a while", old, a));
        }
        self.home.own = own;
        if !stale.is_empty() && !self.home.building {
            self.build_periodic(&stale);
        }
    }

    /// Builds the given periodic mixes from related tracks of your most played
    /// songs in each one's window. Each mix avoids the others' songs and what
    /// you played in the last two days.
    fn build_periodic(&mut self, keys: &[&str]) {
        let now = crate::listens::now();
        let recent: std::collections::HashSet<u64> =
            self.listens.tracks.keys().copied().filter(|id| self.listens.played_within(*id, now, 2 * 86_400)).collect();
        let favourites = self.listens.on_repeat(now);
        // What each mix to build needs: (key, period, seeds, length).
        let jobs: Vec<(String, u64, Vec<u64>, usize)> = PERIODIC
            .iter()
            .filter(|(k, ..)| keys.contains(k))
            .map(|(k, _, _, days, seeds, len)| {
                let mut s = self.listens.seeds(now, *seeds, days * 86_400);
                if s.is_empty() {
                    s = self.listens.seeds(now, *seeds, 60 * 86_400); // quiet spell: look further back
                }
                (k.to_string(), period(k), s, *len)
            })
            .filter(|(.., s, _)| !s.is_empty())
            .collect();
        if jobs.is_empty() {
            return;
        }
        // Songs already in the mixes being kept.
        let mut taken: std::collections::HashSet<u64> = self
            .home
            .periodic
            .iter()
            .filter(|(k, _)| !keys.contains(&k.as_str()))
            .flat_map(|(_, (_, ids))| ids.iter().copied())
            .collect();
        let less: std::collections::HashSet<u64> = self.listens.less.keys().copied().collect();
        let artists = self.listens.unwanted_artists();
        self.home.building = true;
        self.spawn(move |api, send| {
            let mut built = Vec::new();
            let mut related_of = std::collections::HashMap::new();
            for (key, period, seeds, len) in jobs {
                let mut lists: Vec<Vec<u64>> = Vec::new();
                for seed in &seeds {
                    if !related_of.contains_key(seed) {
                        let ids: Vec<u64> = api
                            .related(*seed)
                            .map(|r| {
                                r.into_iter()
                                    .filter(|t| t.availability() == crate::api::models::Availability::Playable)
                                    .filter(|t| !less.contains(&t.id) && !artists.contains(&t.user.id))
                                    .map(|t| t.id)
                                    .collect()
                            })
                            .unwrap_or_default();
                        related_of.insert(*seed, ids);
                    }
                    lists.push(related_of[seed].clone());
                }
                // Take turns from each seed's related songs.
                let mut ids = Vec::new();
                for i in 0..30 {
                    for l in &lists {
                        if let Some(id) = l.get(i) {
                            if ids.len() < len && !recent.contains(id) && taken.insert(*id) {
                                ids.push(*id);
                            }
                        }
                    }
                }
                crate::listens::shuffle(&mut ids, period);
                // A few of your favourites in between.
                let mut n = 0;
                for id in favourites.iter().copied() {
                    if n == 4 || ids.is_empty() {
                        break;
                    }
                    if taken.insert(id) {
                        n += 1;
                        ids.insert((n * 8).min(ids.len()), id);
                    }
                }
                built.push((key, period, ids));
            }
            send(Msg::OwnMixes(built));
        });
    }

    pub(super) fn own_mixes_built(&mut self, built: Vec<(String, u64, Vec<u64>)>) {
        self.home.building = false;
        for (key, period, ids) in built {
            self.home.periodic.insert(key, (period, ids));
        }
        self.save_periodic();
        self.refresh_own_mixes();
    }

    pub(super) fn save_periodic(&self) {
        if let Ok(text) = serde_json::to_string(&self.home.periodic) {
            let _ = std::fs::write(mixes_file(), text);
        }
    }

    pub(super) fn load_home(&mut self) {
        self.refresh_own_mixes();
        // Once: start the listening log off with your SoundCloud history.
        if !self.listens.imported {
            self.spawn(|api, send| {
                #[derive(serde::Deserialize)]
                struct Entry {
                    played_at: u64,
                    track: Option<Track>,
                }
                let mut out = Vec::new();
                let mut url = Some("/me/play-history/tracks?limit=200&linked_partitioning=1".to_string());
                // A few pages at most (SoundCloud keeps a limited history anyway).
                for _ in 0..3 {
                    let Some(u) = url.take() else { break };
                    let Ok(page) = api.get::<ApiPage<Entry>>(&u) else { return };
                    out.extend(page.collection.into_iter().filter_map(|e| e.track.map(|t| (t, e.played_at / 1000))));
                    url = page.next_href;
                }
                send(Msg::ImportListens(out));
            });
        }
        let key = format!("home-{}", self.me);
        let show_saved = self.home.sections.is_empty();
        self.home.started = true;
        self.home.loading = true;
        self.spawn(move |api, send| {
            if show_saved {
                if let Some(sections) = meta::load(&key).and_then(|b| parse(&b).ok()) {
                    send(Msg::Home { cached: true, result: Ok(sections) });
                }
            }
            let result = api.get_raw(&Api::home_url()).and_then(|body| {
                let sections = parse(&body)?;
                meta::save(&key, &body);
                Ok(sections)
            });
            send(Msg::Home { cached: false, result });
            send(Msg::History(fetch_history(api)));
            send(Msg::HomeExtras { continue_items: fetch_continue(api).unwrap_or_default(), fresh: fetch_fresh(api).unwrap_or_default() });
        });
    }

    pub(super) fn home_loaded(&mut self, cached: bool, result: Result<Vec<Selection>, ApiError>) {
        let home = &mut self.home;
        match result {
            Ok(sections) => {
                home.sections = sections;
                home.from_cache = cached;
                home.error = None;
                if !cached {
                    home.loading = false;
                }
            }
            Err(e) => {
                home.loading = false;
                home.error = Some(match (&e, home.sections.is_empty()) {
                    (ApiError::Offline(_), false) => "Offline - showing your saved home page".into(),
                    _ => e.to_string(),
                });
            }
        }
    }

    pub(super) fn home_ui(&mut self, ui: &mut egui::Ui) {
        if !self.home.started {
            self.load_home();
        }
        self.unseen_releases = 0; // they're in Fresh drops, right here
        let mut refresh = false;
        let mut menu = super::overlay_ui::MenuResult::default();
        ui.horizontal(|ui| {
            ui.heading("Home");
            if self.home.loading {
                ui.spinner();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                refresh = ui.add_enabled(!self.home.loading, egui::Button::new("↻")).on_hover_text("Refresh").clicked();
                menu = super::overlay_ui::overlay_menu(ui, &mut self.overlay_menu);
            });
        });
        status_line(ui, self.home.error.as_deref(), self.home.from_cache && self.home.loading);
        ui.add_space(6.0);

        let mut action = None;
        let liked = &self.liked;
        // The mix the queue came from, and whether it's playing (not paused).
        let playing = self.playing_list.map(|id| (id, !self.player.is_paused() && self.player.now().is_some()));
        egui::ScrollArea::vertical().id_salt("home").auto_shrink(false).show(ui, |ui| {
            if !self.home.own.is_empty() {
                ui.label(RichText::new("Made in Cumulus").size(18.0).strong())
                    .on_hover_text("Mixes from what you've played in Cumulus. Your listening is kept on this computer only.");
                ui.add_space(4.0);
                egui::ScrollArea::horizontal().id_salt("home-own").show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        for m in &self.home.own {
                            if let Some(a) = tile(ui, &self.art, &HomeItem::Mix(m.clone()), playing) {
                                action = Some(a);
                            }
                        }
                    });
                });
                ui.add_space(16.0);
            }
            if !self.home.continue_items.is_empty() {
                ui.label(RichText::new("Continue listening").size(18.0).strong());
                ui.add_space(4.0);
                egui::ScrollArea::horizontal().id_salt("home-continue").show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        for item in &self.home.continue_items {
                            if let Some(a) = tile(ui, &self.art, item, playing) {
                                action = Some(a);
                            }
                        }
                    });
                });
                ui.add_space(16.0);
            }
            if !self.home.fresh.is_empty() {
                ui.label(RichText::new("Fresh drops").size(18.0).strong())
                    .on_hover_text("New uploads from people you follow, from the last two weeks");
                ui.add_space(4.0);
                egui::ScrollArea::horizontal().id_salt("home-fresh").show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        for (n, t) in self.home.fresh.iter().enumerate() {
                            if let Some(a) = track_tile(ui, &self.art, liked, t, n, HomeAction::PlayFresh) {
                                action = Some(a);
                            }
                        }
                    });
                });
                ui.add_space(16.0);
            }
            for (i, section) in self.home.sections.iter().enumerate() {
                // "Recently Played": the songs themselves, each with its own cover.
                if section.urn.contains(":recently-played") && !self.home.history.is_empty() {
                    ui.label(RichText::new(&section.title).size(18.0).strong());
                    ui.add_space(4.0);
                    egui::ScrollArea::horizontal().id_salt(("home-row", i)).show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            for (n, t) in self.home.history.iter().enumerate() {
                                if let Some(a) = track_tile(ui, &self.art, liked, t, n, HomeAction::PlayHistory) {
                                    action = Some(a);
                                }
                            }
                        });
                    });
                    ui.add_space(16.0);
                    continue;
                }
                let items: Vec<&HomeItem> =
                    section.items.collection.iter().filter(|it| !matches!(it, HomeItem::Other)).collect();
                if items.is_empty() {
                    continue;
                }
                ui.label(RichText::new(&section.title).size(18.0).strong());
                ui.add_space(4.0);
                egui::ScrollArea::horizontal().id_salt(("home-row", i)).show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        for item in items {
                            if let Some(a) = tile(ui, &self.art, item, playing) {
                                action = Some(a);
                            }
                        }
                    });
                });
                ui.add_space(16.0);
            }
        });

        // Debug builds: CUMULUS_DEV_OPEN=1 opens the first mix once, for screenshots.
        #[cfg(debug_assertions)]
        if action.is_none() && std::env::var_os("CUMULUS_DEV_OPEN").is_some() {
            if let Some(m) = self.home.sections.iter().flat_map(|s| &s.items.collection).find_map(|it| match it {
                HomeItem::Mix(m) => Some(m.clone()),
                _ => None,
            }) {
                // SAFETY: only the UI thread reads this dev-only flag.
                unsafe { std::env::remove_var("CUMULUS_DEV_OPEN") };
                action = Some(HomeAction::OpenMix(m));
            }
        }
        // Debug builds: CUMULUS_DEV_MIX=<key>[:more|less|save] opens one of
        // Cumulus's own mixes and does that to its first song, for tests.
        #[cfg(debug_assertions)]
        if let Ok(v) = std::env::var("CUMULUS_DEV_MIX") {
            let (key, what) = v.split_once(':').unwrap_or((&v, ""));
            if let Some(m) = self.home.own.iter().find(|m| m.urn == format!("cumulus:mix:{key}")).cloned() {
                // SAFETY: only the UI thread reads this dev-only flag.
                unsafe { std::env::remove_var("CUMULUS_DEV_MIX") };
                let (id, first) = (m.local_id(), m.track_ids()[0]);
                self.push_page(Page::Playlist(PlaylistView::from_ids(Arc::new(m.as_playlist()), m.track_ids())));
                let stub = format!(r#"{{"id":{first},"title":"first song","user":{{}}}}"#);
                if let Ok(t) = serde_json::from_str::<Track>(&stub) {
                    match what {
                        "more" | "less" => self.rate_song(&Arc::new(t), what == "more", id),
                        "save" => self.save_mix(id),
                        _ => {}
                    }
                }
                return;
            }
        }
        match action {
            Some(HomeAction::OpenMix(m)) => {
                let view = PlaylistView::from_ids(Arc::new(m.as_playlist()), m.track_ids());
                self.push_page(Page::Playlist(view));
            }
            Some(HomeAction::PlayMix(m)) => {
                let items = m.track_ids().into_iter().map(|id| QueueItem { id, track: None }).collect();
                self.play_list(items, 0);
                self.playing_list = Some(m.local_id());
                self.status = Some(super::Status { text: format!("Playing {}", m.title), at: Instant::now(), error: false });
            }
            Some(HomeAction::TogglePlay) => self.toggle_play(),
            Some(HomeAction::OpenPlaylist(p)) => self.open_playlist(p),
            Some(HomeAction::PlayHistory(n)) => {
                let items = self.home.history.iter().map(|t| QueueItem { id: t.id, track: Some(t.clone()) }).collect();
                self.play_list(items, n);
            }
            Some(HomeAction::PlayFresh(n)) => {
                let items = self.home.fresh.iter().map(|t| QueueItem { id: t.id, track: Some(t.clone()) }).collect();
                self.play_list(items, n);
            }
            Some(HomeAction::Track(a, t)) => self.track_action(a, t),
            None => {}
        }
        self.handle_menu(menu);
        if refresh {
            self.load_home();
        }
    }
}

/// A song tile (Recently Played): its own artwork; click plays it,
/// right-click gives the usual track menu.
fn track_tile(
    ui: &mut egui::Ui,
    art: &crate::cache::art::ArtCache,
    liked: &std::collections::HashSet<u64>,
    track: &Arc<Track>,
    index: usize,
    play: fn(usize) -> HomeAction,
) -> Option<HomeAction> {
    let mut action = None;
    ui.allocate_ui_with_layout(vec2(TILE, TILE + 46.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(TILE);
        let img = rows::artwork(ui, art, track.artwork(), TILE, "t300x300")
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Play");
        if ui.rect_contains_pointer(img.rect) {
            let center = img.rect.center();
            ui.painter().rect_filled(img.rect, 4.0, hover().gamma_multiply(0.35));
            ui.painter().circle_filled(center, 24.0, Color32::from_black_alpha(200));
            rows::play_pause_icon(ui.painter(), center, false, 1.0, Color32::WHITE);
        }
        if img.clicked() {
            action = Some(if track.availability() == crate::api::models::Availability::Drm {
                HomeAction::Track(TrackAction::OpenOnSoundCloud, track.clone())
            } else {
                play(index)
            });
        }
        img.context_menu(|ui| {
            if let Some(a) = rows::track_menu(ui, track, liked.contains(&track.id), false) {
                action = Some(if a == TrackAction::Play { play(index) } else { HomeAction::Track(a, track.clone()) });
            }
        });
        ui.add_space(4.0);
        let name = ui
            .add(egui::Label::new(RichText::new(&track.title).strong()).truncate().selectable(false).sense(Sense::click()))
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Track details, related tracks and playlists");
        if name.hovered() {
            ui.painter().hline(name.rect.x_range(), name.rect.bottom(), Stroke::new(1.0, ui.visuals().text_color()));
        }
        if name.clicked() {
            action = Some(HomeAction::Track(TrackAction::OpenTrack, track.clone()));
        }
        ui.add(egui::Label::new(RichText::new(&track.user.username).small().color(muted())).truncate().selectable(false));
    });
    action
}

/// One tile: artwork, title, subtitle. Mixes get a ▶ while hovered; the
/// mix that's playing keeps a ⏸ (▶ while paused) that pauses/resumes it.
fn tile(
    ui: &mut egui::Ui,
    art: &crate::cache::art::ArtCache,
    item: &HomeItem,
    playing: Option<(u64, bool)>,
) -> Option<HomeAction> {
    let (title, subtitle, artwork, mix) = match item {
        HomeItem::Mix(m) => (m.title.as_str(), m.subtitle().to_string(), m.artwork(), Some(m)),
        HomeItem::Playlist(p) => (p.title.as_str(), p.user.username.clone(), p.artwork(), None),
        HomeItem::Other => return None,
    };
    let mut action = None;
    ui.allocate_ui_with_layout(vec2(TILE, TILE + 46.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(TILE);
        let img = rows::artwork(ui, art, artwork, TILE, "t300x300").on_hover_cursor(CursorIcon::PointingHand);
        let hovered = ui.rect_contains_pointer(img.rect);
        let play_center = img.rect.center();
        let on_play = mix.is_some()
            && hovered
            && ui.pointer_hover_pos().is_some_and(|p| p.distance(play_center) <= 24.0);
        // Some(is playing) when this tile is the mix the queue came from.
        let active = mix.and_then(|m| playing.filter(|(id, _)| *id == m.local_id()).map(|(_, p)| p));
        if hovered {
            ui.painter().rect_filled(img.rect, 4.0, hover().gamma_multiply(0.35));
        }
        if mix.is_some() && (hovered || active.is_some()) {

            let fill = if active.is_some() { accent() } else { Color32::from_black_alpha(if on_play { 230 } else { 170 }) };
            let fill = if active.is_some() && on_play { fill.gamma_multiply(1.2) } else { fill };
            ui.painter().circle_filled(play_center, 24.0, fill);
            rows::play_pause_icon(ui.painter(), play_center, active == Some(true), 1.0, Color32::WHITE);
        }
        let open = || match item {
            HomeItem::Mix(m) => Some(HomeAction::OpenMix(m.clone())),
            HomeItem::Playlist(p) => Some(HomeAction::OpenPlaylist(Arc::new(p.clone()))),
            HomeItem::Other => None,
        };
        if img.clicked() {
            action = match mix {
                Some(_) if on_play && active.is_some() => Some(HomeAction::TogglePlay),
                Some(m) if on_play => Some(HomeAction::PlayMix(m.clone())),
                _ => open(),
            };
        }
        ui.add_space(4.0);
        // The title opens the mix/playlist too (underlined on hover).
        let name = ui
            .add(egui::Label::new(RichText::new(title).strong()).truncate().selectable(false).sense(Sense::click()))
            .on_hover_cursor(CursorIcon::PointingHand);
        if name.hovered() {
            ui.painter().hline(name.rect.x_range(), name.rect.bottom(), Stroke::new(1.0, ui.visuals().text_color()));
        }
        if name.clicked() {
            action = open();
        }
        ui.add(egui::Label::new(RichText::new(subtitle).small().color(muted())).truncate().selectable(false));
    });
    action
}


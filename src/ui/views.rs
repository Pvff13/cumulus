//! The main content area: library lists, playlist and artist pages, search,
//! and what happens when a row's action is used.

use std::sync::Arc;

use eframe::egui::{self, Align, Layout, RichText};

use super::library::{Entry, FeedKind, Row};
use super::rows::{self, RowCtx, TrackAction};
use super::theme::muted;
use super::{App, ArtistInfo, Msg, Nav, Page, status_line};
use crate::api::models::{Playlist, Track};
use crate::api::SearchKind;
use crate::player::QueueItem;

impl App {
    pub(super) fn content_ui(&mut self, ui: &mut egui::Ui) {
        match self.pages.last() {
            Some(Page::Playlist(_)) => self.playlist_ui(ui),
            Some(Page::Artist(a)) => {
                let a = a.clone();
                self.artist_ui(ui, &a);
            }
            Some(Page::Track(_)) => self.track_ui(ui),
            None => match (self.nav, self.nav.feed()) {
                (_, Some(kind)) => {
                    let nav = self.nav;
                    self.feed_ui(ui, kind, Some(nav.label()), nav.empty_text());
                }
                (Nav::Home, None) => self.home_ui(ui),
                (Nav::Settings, None) => self.settings_ui(ui),
                (Nav::Discover, None) => self.discover_ui(ui),
                (Nav::Local, None) => self.local_ui(ui),
                (_, None) => self.search_ui(ui),
            },
        }
    }

    fn back_button(&mut self, ui: &mut egui::Ui) {
        if ui.button("← Back").clicked() {
            self.go_back();
        }
        ui.add_space(8.0);
    }

    /// A paginated list (library, search results or an artist's tracks).
    fn feed_ui(&mut self, ui: &mut egui::Ui, kind: FeedKind, title: Option<&str>, empty: &str) {
        if !self.feeds.get(&kind).is_some_and(|f| f.started) {
            self.load_feed(kind, true);
        }
        let mut menu = super::overlay_ui::MenuResult::default();
        let mut new_sort = None;
        let feed = &self.feeds[&kind];
        let mut refresh = false;
        ui.horizontal(|ui| {
            if let Some(t) = title {
                ui.heading(t);
            }
            if feed.loading {
                ui.spinner();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                refresh = ui.add_enabled(!feed.loading, egui::Button::new("↻")).on_hover_text("Refresh").clicked();
                menu = super::overlay_ui::overlay_menu(ui, &mut self.overlay_menu);
                if kind == FeedKind::Likes {
                    let label = format!("Sort: {} ▾", self.likes_sort.label());
                    egui::containers::menu::MenuButton::new(label).ui(ui, |ui| {
                        for s in super::library::LikesSort::ALL {
                            if ui.selectable_label(self.likes_sort == s, s.label()).clicked() {
                                new_sort = Some(s);
                                ui.close();
                            }
                        }
                    });
                }
            });
        });
        status_line(ui, feed.error.as_deref(), feed.from_cache && feed.loading);
        // Your own lists and artists' lists get a "search in this list" box.
        // (Not the stream, which never ends.)
        let by_artist = kind.artist().is_some();
        let searchable = by_artist || (title.is_some() && kind != FeedKind::Stream);
        if searchable && !feed.rows.is_empty() {
            let hint = match kind {
                FeedKind::Artist(_) => "Search their tracks…".to_string(),
                FeedKind::ArtistTop(_) => "Search their popular tracks…".to_string(),
                FeedKind::ArtistAlbums(_) => "Search their albums…".to_string(),
                FeedKind::ArtistPlaylists(_) => "Search their playlists…".to_string(),
                FeedKind::ArtistReposts(_) => "Search their reposts…".to_string(),
                FeedKind::ArtistRelated(_) => "Search related artists…".to_string(),
                _ => format!("Search in {}…", title.unwrap_or_default()),
            };
            if let Some(f) = self.feeds.get_mut(&kind) {
                ui.add_space(4.0);
                filter_box(ui, &mut f.filter, &hint);
                if by_artist && !f.filter.trim().is_empty() && f.search_paused() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Searched the first {}.", f.rows.len())).small().color(muted()));
                        if ui.small_button("Search further").clicked() {
                            f.search_extra = f.rows.len();
                        }
                    });
                }
            }
        }
        let feed = &self.feeds[&kind];
        let words = if searchable { super::library::filter_words(&feed.filter) } else { Vec::new() };
        // Searching needs the whole list: keep loading pages.
        let paused = by_artist && feed.search_paused();
        if !words.is_empty() && feed.next.is_some() && !feed.loading && feed.error.is_none() && !paused {
            self.load_feed(kind, false);
        }
        let feed = &self.feeds[&kind];
        // Which rows are shown, when searching.
        let shown: Option<Vec<usize>> = (!words.is_empty())
            .then(|| feed.rows.iter().enumerate().filter(|(_, r)| r.matches(&words)).map(|(i, _)| i).collect());
        ui.add_space(6.0);

        if feed.rows.is_empty() {
            if !feed.loading && feed.error.is_none() {
                ui.label(RichText::new(empty).color(muted()));
            }
        } else if shown.as_ref().is_some_and(Vec::is_empty) {
            no_matches(ui, feed.loading || (feed.next.is_some() && !paused && feed.error.is_none()));
        } else {
            let cx = RowCtx { art: &self.art, liked: &self.liked, current: self.queue.current_id(), local_list: false, ratings: None };
            let mut open: Option<Arc<Playlist>> = None;
            let mut artist: Option<ArtistInfo> = None;
            let mut action: Option<(usize, TrackAction)> = None;
            let mut more = false;
            ui.spacing_mut().item_spacing.y = 2.0;
            let count = shown.as_ref().map_or(feed.rows.len(), Vec::len);
            egui::ScrollArea::vertical().id_salt(kind).auto_shrink(false).show_rows(
                ui,
                rows::row_height(),
                count,
                |ui, range| {
                    for n in range.clone() {
                        let i = shown.as_ref().map_or(n, |s| s[n]);
                        match &feed.rows[i] {
                            Row::Track { track, note, at } => {
                                let played = at.map(|t| crate::listens::ago(t, crate::listens::now()));
                                if let Some(a) = rows::track_row(ui, &cx, track, note.as_deref().or(played.as_deref())) {
                                    action = Some((i, a));
                                }
                            }
                            Row::Playlist { playlist, note } => {
                                if rows::playlist_row(ui, cx.art, playlist, note.as_deref()).clicked() {
                                    open = Some(playlist.clone());
                                }
                            }
                            Row::User(u) => {
                                if rows::user_row(ui, cx.art, u) {
                                    artist = Some(ArtistInfo {
                                        id: u.id,
                                        username: u.username.clone(),
                                        permalink_url: u.permalink_url.clone(),
                                        avatar_url: u.avatar_url.clone(),
                                    });
                                }
                            }
                        }
                    }
                    if range.end == count && feed.loading {
                        ui.horizontal(|ui| ui.spinner());
                    }
                    more = shown.is_none() && feed.wants_more(range.end);
                },
            );
            #[cfg(debug_assertions)]
            dev_actions(feed, &mut open, &mut action);

            if let Some((clicked, a)) = action {
                let feed = &self.feeds[&kind];
                if let Row::Track { track, .. } = &feed.rows[clicked] {
                    let track = track.clone();
                    if a == TrackAction::Play {
                        // Queue every track in the list (or every match, when
                        // searching), starting at the clicked one.
                        let listed: Vec<usize> = shown.unwrap_or_else(|| (0..feed.rows.len()).collect());
                        let tracks: Vec<(usize, &Arc<Track>)> = listed
                            .into_iter()
                            .filter_map(|i| match &feed.rows[i] {
                                Row::Track { track, .. } => Some((i, track)),
                                _ => None,
                            })
                            .collect();
                        let start = tracks.iter().filter(|(i, _)| *i < clicked).count();
                        let items = tracks
                            .into_iter()
                            .map(|(_, t)| queue_item(t))
                            .collect();
                        self.play_list(items, start);
                    } else {
                        self.track_action(a, track);
                    }
                }
            }
            if let Some(p) = open {
                self.open_playlist(p);
            }
            if let Some(a) = artist {
                self.open_artist(a);
            }
            if more {
                self.load_feed(kind, false);
            }
        }
        if let Some(s) = new_sort.filter(|s| *s != self.likes_sort) {
            self.likes_sort = s;
            // Recently liked is the server's order: reload. Others need every
            // page, sorted (the loader keeps going until the end).
            if s == super::library::LikesSort::Recent {
                refresh = true;
            } else if let Some(feed) = self.feeds.get_mut(&kind) {
                s.sort(&mut feed.rows);
                if feed.next.is_some() && !feed.loading {
                    self.load_feed(kind, false);
                }
            }
        }
        if refresh {
            self.load_feed(kind, true);
        }
        self.handle_menu(menu);
    }

    fn playlist_ui(&mut self, ui: &mut egui::Ui) {
        self.back_button(ui);
        let art = self.art.clone();
        let current = self.queue.current_id();
        let Some(Page::Playlist(view)) = self.pages.last_mut() else { return };
        let p = view.playlist.clone();
        let is_mix = p.id >= 1 << 63;
        let own_mix = super::mixes::own_mix_key(p.id).is_some();
        let mut save = false;
        ui.horizontal(|ui| {
            let _ = rows::artwork(ui, &art, p.artwork(), 120.0, "t300x300");
            ui.add_space(8.0);
            ui.vertical(|ui| {
                // Mixes get a synthetic id with the top bit set (see SystemPlaylist::local_id).
                let kind = if p.id >= 1 << 63 { "Mix" } else if p.is_album { "Album" } else { "Playlist" };
                ui.label(RichText::new(kind).small().color(muted()));
                ui.add(egui::Label::new(RichText::new(&p.title).heading()).truncate());
                rows::link_label(ui, &p.user.username, &p.user.permalink_url);
                ui.label(RichText::new(format!("{} tracks", p.track_count)).color(muted()));
                if !p.permalink_url.is_empty() {
                    ui.hyperlink_to("Open on SoundCloud ↗", &p.permalink_url);
                }
                if is_mix && !view.entries.is_empty() {
                    save = ui
                        .button("Save as playlist")
                        .on_hover_text("Keeps these songs as a playlist in Local files, before the mix changes")
                        .clicked();
                }
            });
        });
        ui.add_space(8.0);
        status_line(ui, view.error.as_deref(), false);
        if view.loading {
            ui.spinner();
        }
        if !view.entries.is_empty() {
            let kind = if p.id >= 1 << 63 { "mix" } else if p.is_album { "album" } else { "playlist" };
            filter_box(ui, &mut view.filter, &format!("Search in this {kind}…"));
            ui.add_space(4.0);
        }
        let words = super::library::filter_words(&view.filter);
        // Which entries are shown, when searching (tracks not loaded yet
        // can't match until they are).
        let shown: Option<Vec<usize>> = (!words.is_empty()).then(|| {
            view.entries
                .iter()
                .enumerate()
                .filter(|(_, e)| matches!(e, Entry::Loaded(t) if super::library::track_matches(&words, t)))
                .map(|(i, _)| i)
                .collect()
        });

        let cx = RowCtx { art: &art, liked: &self.liked, current, local_list: false, ratings: own_mix.then_some(&self.listens) };
        let mut visible = 0..0;
        let mut action: Option<(usize, TrackAction)> = None;
        ui.spacing_mut().item_spacing.y = 2.0;
        if shown.as_ref().is_some_and(Vec::is_empty) {
            no_matches(ui, view.has_pending());
        } else {
            let count = shown.as_ref().map_or(view.entries.len(), Vec::len);
            egui::ScrollArea::vertical()
                .id_salt(("playlist", p.id))
                .auto_shrink(false)
                .show_rows(ui, rows::row_height(), count, |ui, range| {
                    for n in range.clone() {
                        let i = shown.as_ref().map_or(n, |s| s[n]);
                        match &view.entries[i] {
                            Entry::Loaded(t) => {
                                if let Some(a) = rows::track_row(ui, &cx, t, None) {
                                    action = Some((i, a));
                                }
                            }
                            Entry::Pending(_) => rows::pending_row(ui, "Loading..."),
                            Entry::Missing => rows::pending_row(ui, "Track unavailable"),
                        }
                    }
                    if shown.is_some() && range.end == count && view.has_pending() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Looking through the rest…").color(muted()));
                        });
                    }
                    visible = range;
                });
        }

        let playlist_id = p.id;
        let missing = if shown.is_some() { view.take_all_missing() } else { view.take_missing(visible) };
        // Queue the whole playlist; tracks not fetched yet are filled in when they come up.
        let to_do = action.and_then(|(clicked, a)| {
            let Entry::Loaded(track) = &view.entries[clicked] else { return None };
            let track = track.clone();
            if a != TrackAction::Play {
                return Some((a, track, Vec::new(), 0));
            }
            // Searching: queue the matches only.
            if let Some(shown) = &shown {
                let start = shown.iter().filter(|i| **i < clicked).count();
                let items = shown
                    .iter()
                    .filter_map(|i| match &view.entries[*i] {
                        Entry::Loaded(t) => Some(QueueItem { id: t.id, track: Some(t.clone()) }),
                        _ => None,
                    })
                    .collect();
                return Some((a, track, items, start));
            }
            let start = view.entries[..clicked].iter().filter(|e| !matches!(e, Entry::Missing)).count();
            let items = view
                .entries
                .iter()
                .filter_map(|e| match e {
                    Entry::Loaded(t) => Some(QueueItem { id: t.id, track: Some(t.clone()) }),
                    Entry::Pending(id) => Some(QueueItem { id: *id, track: None }),
                    Entry::Missing => None,
                })
                .collect();
            Some((a, track, items, start))
        });
        for asked in missing {
            self.spawn(move |api, send| {
                let result = api.tracks(&asked);
                send(Msg::Tracks { playlist_id, asked, result });
            });
        }
        match to_do {
            Some((TrackAction::Play, _, items, start)) => {
                self.play_list(items, start);
                self.playing_list = Some(playlist_id);
            }
            Some((TrackAction::MoreLike, track, ..)) => self.rate_song(&track, true, playlist_id),
            Some((TrackAction::LessLike, track, ..)) => self.rate_song(&track, false, playlist_id),
            Some((a, track, _, _)) => self.track_action(a, track),
            None => {}
        }
        if save {
            self.save_mix(playlist_id);
        }
    }

    fn artist_ui(&mut self, ui: &mut egui::Ui, artist: &ArtistInfo) {
        self.back_button(ui);
        let details = self.artist_details.get(&artist.id).and_then(|d| d.as_ref().ok());
        ui.horizontal(|ui| {
            let avatar = details.and_then(|(u, _)| u.avatar_url.as_deref()).or(artist.avatar_url.as_deref());
            let _ = rows::artwork(ui, &self.art, avatar, 84.0, "t300x300");
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("Artist").small().color(muted()));
                ui.heading(&artist.username);
                if let Some((u, _)) = details {
                    let mut stats = Vec::new();
                    if let Some(n) = u.followers_count {
                        stats.push(format!("{} followers", rows::compact(n)));
                    }
                    if let Some(n) = u.track_count {
                        stats.push(format!("{n} tracks"));
                    }
                    if let Some(c) = u.city.as_deref().filter(|c| !c.is_empty()) {
                        stats.push(c.to_string());
                    }
                    ui.label(RichText::new(stats.join("  ·  ")).small().color(muted()));
                }
                if !artist.permalink_url.is_empty() {
                    ui.hyperlink_to("Follow / open on SoundCloud ↗", &artist.permalink_url);
                }
            });
        });
        ui.add_space(6.0);
        let mut tab = self.artist_tabs.get(&artist.id).copied().unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            for t in super::ArtistTab::ALL {
                if ui.selectable_label(tab == t, t.label()).clicked() {
                    tab = t;
                }
            }
        });
        self.artist_tabs.insert(artist.id, tab);
        ui.add_space(6.0);
        match tab.feed(artist.id) {
            Some(kind) => {
                let empty = match tab {
                    super::ArtistTab::Albums => "No albums.",
                    super::ArtistTab::Playlists => "No playlists.",
                    super::ArtistTab::Reposts => "No reposts.",
                    super::ArtistTab::Related => "No related artists.",
                    _ => "No public tracks.",
                };
                // One search per artist: it stays when you switch tabs.
                let text = self.artist_search.get(&artist.id).cloned().unwrap_or_default();
                self.feeds.entry(kind).or_default().filter = text;
                self.feed_ui(ui, kind, None, empty);
                if let Some(f) = self.feeds.get(&kind) {
                    self.artist_search.insert(artist.id, f.filter.clone());
                }
            }
            None => self.artist_about(ui, artist.id),
        }
    }

    /// The About tab: bio and links.
    fn artist_about(&mut self, ui: &mut egui::Ui, id: u64) {
        match self.artist_details.get(&id) {
            None => {
                ui.spinner();
            }
            Some(Err(e)) => {
                ui.label(RichText::new(format!("Couldn't load the profile: {e}")).color(super::theme::error()));
            }
            Some(Ok((user, links))) => {
                egui::ScrollArea::vertical().id_salt(("about", id)).auto_shrink(false).show(ui, |ui| {
                    if let Some(name) = user.full_name.as_deref().filter(|n| !n.trim().is_empty()) {
                        ui.label(RichText::new(name).strong());
                    }
                    match user.description.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
                        Some(bio) => {
                            ui.add(egui::Label::new(bio).wrap());
                        }
                        None => {
                            ui.label(RichText::new("No bio.").color(muted()));
                        }
                    }
                    if !links.is_empty() {
                        ui.add_space(12.0);
                        ui.label(RichText::new("Links").size(16.0).strong());
                        for l in links.iter().filter(|l| l.url.starts_with("http")) {
                            let name = match l.title.as_deref().filter(|t| !t.is_empty()) {
                                Some(t) if !t.eq_ignore_ascii_case(&l.network) => format!("{}: {t}", capitalise(&l.network)),
                                _ => capitalise(&l.network),
                            };
                            ui.hyperlink_to(format!("{name} ↗"), &l.url).on_hover_text(&l.url);
                        }
                    }
                });
            }
        }
    }

    /// Discover: browse by genre.
    pub(super) fn discover_ui(&mut self, ui: &mut egui::Ui) {
        use crate::api::SearchKind;
        use super::library::GENRES;
        ui.heading("Discover");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            for (i, g) in GENRES.iter().enumerate() {
                if ui.selectable_label(self.discover_genre as usize == i, *g).clicked() {
                    self.discover_genre = i as u8;
                }
            }
        });
        ui.add_space(6.0);
        if self.discover_genre == 0 {
            ui.label(RichText::new("What's trending on SoundCloud right now.").small().color(muted()));
            self.discover_kind = SearchKind::Tracks;
        } else {
            ui.horizontal(|ui| {
                for (k, label) in [
                    (SearchKind::Tracks, "Tracks"),
                    (SearchKind::Albums, "Albums"),
                    (SearchKind::People, "Artists"),
                    (SearchKind::Playlists, "Playlists"),
                ] {
                    if ui.selectable_label(self.discover_kind == k, label).clicked() {
                        self.discover_kind = k;
                    }
                }
            });
        }
        ui.add_space(4.0);
        self.feed_ui(ui, FeedKind::Discover(self.discover_kind, self.discover_genre), None, "Nothing found.");
    }

    fn search_ui(&mut self, ui: &mut egui::Ui) {
        // The box itself is the search bar at the top of every page.
        ui.heading("Search");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (kind, label) in [
                (SearchKind::Tracks, "Tracks"),
                (SearchKind::People, "People"),
                (SearchKind::Playlists, "Playlists"),
                (SearchKind::Albums, "Albums"),
            ] {
                if ui.selectable_label(self.search_kind == kind, label).clicked() {
                    self.search_kind = kind;
                }
            }
        });
        ui.add_space(4.0);
        if self.search_query.is_empty() {
            ui.label(RichText::new("Type in the search bar above to search SoundCloud.").color(muted()));
            return;
        }
        let kind = FeedKind::Search(self.search_kind);
        self.feed_ui(ui, kind, None, "No results.");
    }

    /// Everything a row can ask for except Play (which needs the whole list).
    pub(super) fn track_action(&mut self, action: TrackAction, track: Arc<Track>) {
        let title = track.title.clone();
        // The user's own files have no SoundCloud page, likes or artist.
        let soundcloud_only = matches!(
            action,
            TrackAction::LikeOnSoundCloud
                | TrackAction::AddToPlaylistOnSoundCloud
                | TrackAction::OpenOnSoundCloud
                | TrackAction::OpenTrack
                | TrackAction::Download
                | TrackAction::OpenArtist
                | TrackAction::NotInterested
                | TrackAction::BlockArtist
                | TrackAction::AddToSession
        );
        if track.local_path.is_some() && soundcloud_only {
            self.info("That's a file on your PC, so it has no SoundCloud page.");
            return;
        }
        match action {
            TrackAction::AddToLocal(i) => self.add_to_local_playlist(i, &track),
            TrackAction::RemoveFromLocal => self.remove_from_local_playlist(&track),
            TrackAction::AddToSession => self.request_song(&track),
            TrackAction::Play => self.play_list(vec![queue_item(&track)], 0),
            // Only offered in Cumulus's mixes, which handle them themselves.
            TrackAction::MoreLike | TrackAction::LessLike => {}
            TrackAction::LikeOnSoundCloud | TrackAction::AddToPlaylistOnSoundCloud => {
                // SoundCloud puts likes and playlist edits behind a browser
                // check, so you do them on soundcloud.com's own page, in a
                // Cumulus window signed in like the sign-in window. Your
                // likes / playlists are re-read when it closes (or when you
                // come back to this window).
                let what = if action == TrackAction::LikeOnSoundCloud {
                    "click Like there"
                } else {
                    "use More → Add to playlist there"
                };
                self.open_on_soundcloud(&format!("“{title}”"), track.permalink_url.clone(), what, action);
            }
            TrackAction::PlayNext | TrackAction::AddToQueue => {
                let was_empty = self.queue.is_empty();
                let item = queue_item(&track);
                if item.track.is_none() {
                    self.fetch_queue_tracks(vec![item.id]);
                }
                if action == TrackAction::PlayNext {
                    self.queue.play_next(item);
                    self.info(format!("Playing next: {title}"));
                } else {
                    self.queue.add_to_end(item);
                    self.info(format!("Added to queue: {title}"));
                }
                if was_empty {
                    self.play_queue_at(0);
                } else {
                    self.player.set_next(self.queue.peek_next());
                }
            }
            TrackAction::OpenOnSoundCloud => {
                self.ctx.open_url(egui::OpenUrl::new_tab(&track.permalink_url));
                self.info(format!("“{title}” is DRM-protected, so it only plays on SoundCloud. Opened it in your browser."));
            }
            TrackAction::Download => match track.download() {
                Some(crate::api::models::Download::File) => {
                    if !self.downloading.insert(track.id) {
                        return;
                    }
                    self.info(format!("Downloading “{title}”…"));
                    let id = track.id;
                    self.spawn(move |api, send| {
                        let result = crate::download::save(api, &track);
                        send(Msg::Downloaded { id, title, result });
                    });
                }
                Some(crate::api::models::Download::Link { url, label }) => {
                    self.ctx.open_url(egui::OpenUrl::new_tab(url));
                    self.info(format!("Opened the artist's “{label}” link for “{title}” in your browser"));
                }
                None => {}
            },
            TrackAction::OpenTrack => self.open_track(track),
            TrackAction::NotInterested => {
                self.hide_rules.hide_track(&track);
                self.hide_rules.save();
                self.rehide();
                self.info(format!("Hidden “{title}”. Undo in Settings → Hiding."));
            }
            TrackAction::BlockArtist => {
                self.hide_rules.block_artist(track.user.id, &track.user.username);
                self.hide_rules.save();
                self.rehide();
                self.info(format!("Blocked {}. Undo in Settings → Hiding.", track.user.username));
            }
            TrackAction::OpenArtist => self.open_artist(ArtistInfo {
                id: track.user.id,
                username: track.user.username.clone(),
                permalink_url: track.user.permalink_url.clone(),
                avatar_url: track.user.avatar_url.clone(),
            }),
        }
    }

    /// Global shortcut target for "/".
    /// "/" or Ctrl+F: put the cursor in the search bar (any page).
    /// Opens a soundcloud.com page for something only the website can do
    /// (like, add to playlist, follow): in a Cumulus window signed in like the
    /// sign-in window, or in your own browser if you chose that in Settings.
    /// Your likes / playlists / follows are re-read when you come back.
    pub(super) fn open_on_soundcloud(&mut self, name: &str, url: String, what: &str, action: TrackAction) {
        if url.is_empty() {
            return;
        }
        self.recheck_on_focus = Some(action);
        if self.soundcloud_in_browser {
            self.info(format!("Opened {name} in your browser: {what}. Cumulus picks it up when you come back."));
            self.ctx.open_url(egui::OpenUrl::new_tab(url));
        } else {
            self.info(format!("Opened {name} in a SoundCloud window: {what}, then close it"));
            self.spawn(move |_, send| send(Msg::SoundCloudPageClosed(action, crate::auth::open_page(&url).err())));
        }
    }

    pub(super) fn focus_search(&mut self) {
        self.focus_search = true;
    }
}

/// Debug builds: CUMULUS_DEV_OPEN=1 opens the first playlist and
/// CUMULUS_DEV_PLAY=1 plays the first track, once each, for testing.
#[cfg(debug_assertions)]
fn dev_actions(
    feed: &super::library::Feed,
    open: &mut Option<Arc<Playlist>>,
    action: &mut Option<(usize, TrackAction)>,
) {
    let take = |name: &str| {
        let set = std::env::var_os(name).is_some();
        // SAFETY: only the UI thread reads these dev-only flags.
        unsafe { std::env::remove_var(name) };
        set
    };
    if open.is_none() && take("CUMULUS_DEV_OPEN") {
        *open = feed.rows.iter().find_map(|r| match r {
            Row::Playlist { playlist, .. } => Some(playlist.clone()),
            _ => None,
        });
    }
    if action.is_none() && take("CUMULUS_DEV_PLAY") {
        *action = feed
            .rows
            .iter()
            .position(|r| matches!(r, Row::Track { .. }))
            .map(|i| (i, TrackAction::Play));
    }
}

/// "instagram" -> "Instagram".
/// The "search in this list" box, with a clear button. Esc clears it too.
fn filter_box(ui: &mut egui::Ui, text: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(260.0));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            text.clear();
        }
        if !text.is_empty() && ui.small_button("✕").on_hover_text("Clear the search").clicked() {
            text.clear();
        }
    });
}

/// Nothing in the list matches the search (yet, if more is still loading).
fn no_matches(ui: &mut egui::Ui, still_loading: bool) {
    ui.horizontal(|ui| {
        if still_loading {
            ui.spinner();
            ui.label(RichText::new("Looking through the whole list…").color(muted()));
        } else {
            ui.label(RichText::new("Nothing matches.").color(muted()));
        }
    });
}

/// A list entry as a queue entry. Ones that only have their details (from
/// the listening log) are fetched in full by the queue.
fn queue_item(t: &Arc<Track>) -> QueueItem {
    QueueItem { id: t.id, track: (!t.is_stub()).then(|| t.clone()) }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}


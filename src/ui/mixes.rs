//! Steering Cumulus's own mixes ("more / less like this") and keeping a mix
//! as a local playlist.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::library::{Entry, PlaylistView};
use super::{App, Msg};
use crate::api::models::{Availability, Track, mix_id};
use crate::local::LocalPlaylist;
use crate::player::QueueItem;

/// Similar songs added to a mix for one "more like this".
const MORE: usize = 5;

/// Which of Cumulus's own mixes a page or queue id belongs to.
pub fn own_mix_key(id: u64) -> Option<&'static str> {
    ["daily", "weekly", "monthly", "on-repeat", "rediscover"].into_iter().find(|k| mix_id(&format!("cumulus:mix:{k}")) == id)
}

impl App {
    /// 👍 / 👎 on a song of one of Cumulus's mixes (`mix` is the mix's id).
    pub(super) fn rate_song(&mut self, track: &Arc<Track>, more: bool, mix: u64) {
        let now = crate::listens::now();
        let on = if more { self.listens.toggle_more(track, now) } else { self.listens.toggle_less(track, now) };
        self.listens.save();
        let title = &track.title;
        if !on {
            self.info(format!("“{title}” no longer steers your mixes"));
        } else if more {
            self.info(format!("More like “{title}”: similar songs are on their way, and your next mixes lean towards it"));
            self.more_like(track.id, mix);
        } else {
            self.info(format!("Less like “{title}”: it's out of your mixes. Undo in Settings → Your listening."));
            self.drop_from_mixes(track.id);
        }
    }

    /// Finds similar songs to put after `id` in its mix.
    fn more_like(&mut self, id: u64, mix: u64) {
        let Some(key) = own_mix_key(mix).filter(|k| self.home.periodic.contains_key(*k)) else { return };
        let less: HashSet<u64> = self.listens.less.keys().copied().collect();
        let artists = self.listens.unwanted_artists();
        self.spawn(move |api, send| {
            let ids = api.related(id).unwrap_or_default();
            let ids = ids
                .into_iter()
                .filter(|t| t.availability() == Availability::Playable && !less.contains(&t.id) && !artists.contains(&t.user.id))
                .map(|t| t.id)
                .collect();
            send(Msg::MoreLike { key, after: id, ids });
        });
    }

    pub(super) fn more_like_found(&mut self, key: &'static str, after: u64, ids: Vec<u64>) {
        let used: HashSet<u64> = self.home.periodic.values().flat_map(|(_, l)| l.iter().copied()).collect();
        let ids: Vec<u64> = ids.into_iter().filter(|i| !used.contains(i)).take(MORE).collect();
        let Some((_, list)) = self.home.periodic.get_mut(key) else { return };
        let Some(at) = list.iter().position(|i| *i == after) else { return };
        if ids.is_empty() {
            self.info("No new similar songs found this time; your next mixes still lean towards it");
            return;
        }
        list.splice(at + 1..at + 1, ids.iter().copied());
        self.save_periodic();
        self.refresh_own_mixes();
        let mix = mix_id(&format!("cumulus:mix:{key}"));
        if let Some(view) = self.playlist_page(mix) {
            if let Some(at) = view.entries.iter().position(|e| entry_id(e) == Some(after)) {
                view.entries.splice(at + 1..at + 1, ids.iter().map(|i| Entry::Pending(*i)));
                recount(view);
            }
        }
        // Listening to this mix and it's the current song: they're up next.
        if self.playing_list == Some(mix) && self.queue.current_id() == Some(after) {
            for id in ids.iter().rev().filter(|i| !self.queue.contains(**i)).copied().collect::<Vec<_>>() {
                self.queue.play_next(QueueItem { id, track: None });
            }
            self.fetch_queue_tracks(ids.clone());
            self.player.set_next(self.queue.peek_next());
        }
        self.info(format!("Added {} similar songs to the mix", ids.len()));
    }

    /// "Less like this": out of the mixes, the open pages and what's coming up.
    fn drop_from_mixes(&mut self, id: u64) {
        for (_, list) in self.home.periodic.values_mut() {
            list.retain(|i| *i != id);
        }
        self.save_periodic();
        self.refresh_own_mixes();
        for page in &mut self.pages {
            if let super::Page::Playlist(view) = page {
                if own_mix_key(view.playlist.id).is_some() {
                    view.entries.retain(|e| entry_id(e) != Some(id));
                    recount(view);
                }
            }
        }
        if self.playing_list.and_then(own_mix_key).is_some() {
            for p in (self.queue.position() + 1..self.queue.len()).rev() {
                if self.queue.at(p).is_some_and(|i| i.id == id) {
                    self.queue.remove_at(p);
                }
            }
            if self.queue.current_id() == Some(id) {
                self.next();
            } else {
                self.player.set_next(self.queue.peek_next());
            }
        }
    }

    /// Keeps the mix shown on `view_id`'s page as a local playlist (Daily
    /// mixes are replaced the next day). The songs' details are fetched first.
    pub(super) fn save_mix(&mut self, view_id: u64) {
        let Some(view) = self.playlist_page(view_id) else { return };
        let title = view.playlist.title.clone();
        let ids: Vec<u64> = view.entries.iter().filter_map(entry_id).collect();
        let mut known: HashMap<u64, Arc<Track>> =
            view.entries.iter().filter_map(|e| if let Entry::Loaded(t) = e { Some((t.id, t.clone())) } else { None }).collect();
        self.info(format!("Saving {title}…"));
        self.spawn(move |api, send| {
            let missing: Vec<u64> = ids.iter().copied().filter(|i| !known.contains_key(i)).collect();
            for chunk in missing.chunks(crate::api::IDS_PER_REQUEST) {
                match api.tracks(chunk) {
                    Ok(found) => known.extend(found.into_iter().map(|(id, t)| (id, Arc::new(t)))),
                    Err(e) => return send(Msg::MixSaved { title, result: Err(e.to_string()) }),
                }
            }
            let tracks = ids.iter().filter_map(|i| known.get(i).cloned()).collect();
            send(Msg::MixSaved { title, result: Ok(tracks) });
        });
    }

    pub(super) fn mix_saved(&mut self, title: String, result: Result<Vec<Arc<Track>>, String>) {
        let tracks = match result {
            Ok(t) => t,
            Err(e) => return self.error(format!("Couldn't save {title}: {e}")),
        };
        let name = format!("{title}, {}", crate::listens::date_text(crate::listens::today()));
        let entries = tracks.iter().map(|t| crate::local::Entry::of(t)).collect();
        // Saving the same mix again the same day updates it.
        match self.local_lists.iter_mut().find(|l| l.name == name) {
            Some(l) => l.entries = entries,
            None => self.local_lists.push(LocalPlaylist { name: name.clone(), entries }),
        }
        self.local_lists_changed();
        self.info(format!("Saved “{name}” ({} songs) in Local files", tracks.len()));
    }
}

fn entry_id(e: &Entry) -> Option<u64> {
    match e {
        Entry::Loaded(t) => Some(t.id),
        Entry::Pending(id) => Some(*id),
        Entry::Missing => None,
    }
}

/// Keeps the header's "N tracks" right after songs came or went.
fn recount(view: &mut PlaylistView) {
    Arc::make_mut(&mut view.playlist).track_count = view.entries.len() as u32;
}

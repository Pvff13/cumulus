//! What you've listened to in Cumulus, kept on this computer only
//! (listens.json next to config.json; never sent anywhere). A song counts as
//! listened to once you've heard half of it or four minutes, the same rule
//! as scrobbling.
//!
//! Used for the quiet "like this?" / "follow?" hints in the player bar and
//! for Cumulus's own mixes on Home.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::api::models::Track;

/// Plays of one song before its heart hints "like it?".
pub const LIKE_AFTER: usize = 3;
/// Plays of one artist in the last two weeks before "follow?" is hinted.
pub const FOLLOW_AFTER: usize = 8;
const FOLLOW_WINDOW: u64 = 14 * DAY;
const DAY: u64 = 86_400;
/// Play times kept per song (the newest).
const KEEP_TIMES: usize = 100;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Listens {
    pub tracks: HashMap<u64, Played>,
    /// Songs and artists whose hint you dismissed.
    pub quiet_tracks: HashSet<u64>,
    pub quiet_artists: HashSet<u64>,
    /// Started off from your SoundCloud listening history (done once).
    pub imported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Played {
    pub title: String,
    pub artist_id: u64,
    pub artist: String,
    pub artist_url: String,
    pub artwork: Option<String>,
    /// When it was listened to (unix seconds), oldest first.
    pub times: Vec<u64>,
}

fn file() -> std::path::PathBuf {
    crate::paths::data_dir().join("listens.json")
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Listens {
    pub fn load() -> Self {
        std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(text) = serde_json::to_string(self) {
            let tmp = file().with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, file());
            }
        }
    }

    /// Counts one listen of `track` at `at`.
    pub fn add(&mut self, track: &Track, at: u64) {
        let p = self.tracks.entry(track.id).or_default();
        p.title.clone_from(&track.title);
        p.artist_id = track.user.id;
        p.artist.clone_from(&track.user.username);
        p.artist_url.clone_from(&track.user.permalink_url);
        p.artwork = track.artwork().map(str::to_string);
        p.times.push(at);
        if p.times.len() > KEEP_TIMES {
            p.times.remove(0);
        }
    }

    /// Your SoundCloud play history, merged in once so mixes have something
    /// to go on from the start: (track, played at unix seconds).
    pub fn import(&mut self, history: Vec<(Track, u64)>) {
        for (t, at) in history {
            self.add(&t, at);
        }
        for p in self.tracks.values_mut() {
            p.times.sort_unstable();
        }
        self.imported = true;
    }

    pub fn plays(&self, id: u64) -> usize {
        self.tracks.get(&id).map_or(0, |p| p.times.len())
    }

    /// Listens to the artist's songs since `since`.
    pub fn artist_plays_since(&self, artist: u64, since: u64) -> usize {
        self.tracks
            .values()
            .filter(|p| p.artist_id == artist)
            .map(|p| p.times.iter().filter(|t| **t >= since).count())
            .sum()
    }

    /// Hint "like it?" for this song: played often, not liked, not dismissed.
    pub fn suggest_like(&self, id: u64, liked: bool) -> Option<usize> {
        let n = self.plays(id);
        (!liked && n >= LIKE_AFTER && !self.quiet_tracks.contains(&id)).then_some(n)
    }

    /// Hint "follow?" for this artist: lots of listens lately, not followed.
    pub fn suggest_follow(&self, artist: u64, followed: bool, now: u64) -> Option<usize> {
        if followed || artist == 0 || self.quiet_artists.contains(&artist) {
            return None;
        }
        let n = self.artist_plays_since(artist, now.saturating_sub(FOLLOW_WINDOW));
        (n >= FOLLOW_AFTER).then_some(n)
    }

    /// Your most played songs of the last 30 days (at least two listens).
    pub fn on_repeat(&self, now: u64) -> Vec<u64> {
        let since = now.saturating_sub(30 * DAY);
        let mut list: Vec<(usize, u64, u64)> = self
            .tracks
            .iter()
            .map(|(id, p)| (p.times.iter().filter(|t| **t >= since).count(), p.times.last().copied().unwrap_or(0), *id))
            .filter(|(n, ..)| *n >= 2)
            .collect();
        list.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        list.into_iter().take(50).map(|(.., id)| id).collect()
    }

    /// Songs you played a lot (three or more times) but not in the last 30 days.
    pub fn rediscover(&self, now: u64) -> Vec<u64> {
        let since = now.saturating_sub(30 * DAY);
        let mut list: Vec<(usize, u64)> = self
            .tracks
            .iter()
            .filter(|(_, p)| p.times.len() >= 3 && p.times.last().is_some_and(|t| *t < since))
            .map(|(id, p)| (p.times.len(), *id))
            .collect();
        list.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        list.into_iter().take(50).map(|(_, id)| id).collect()
    }

    /// Songs to build a mix around: the most played of the last `window`
    /// seconds (recent listens count more), at most one per artist.
    pub fn seeds(&self, now: u64, n: usize, window: u64) -> Vec<u64> {
        let since = now.saturating_sub(window);
        let mut scored: Vec<(f64, u64, u64)> = self
            .tracks
            .iter()
            .map(|(id, p)| {
                let score: f64 = p
                    .times
                    .iter()
                    .filter(|t| **t >= since)
                    .map(|t| 1.0 - (now.saturating_sub(*t) as f64 / window.max(1) as f64) * 0.5)
                    .sum();
                (score, p.artist_id, *id)
            })
            .filter(|(s, ..)| *s > 0.0)
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)));
        let mut artists = HashSet::new();
        scored.into_iter().filter(|(_, a, _)| artists.insert(*a)).take(n).map(|(.., id)| id).collect()
    }

    /// Listened to within the last `secs` seconds.
    pub fn played_within(&self, id: u64, now: u64, secs: u64) -> bool {
        self.tracks.get(&id).and_then(|p| p.times.last()).is_some_and(|t| now.saturating_sub(*t) < secs)
    }
}

/// Today's date as a number (days since 1970), for "daily" things.
pub fn today() -> u64 {
    now() / DAY
}

/// (year, month 1-12) of a day number (days since 1970).
pub fn year_month(day: u64) -> (u64, u64) {
    let z = day as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year as u64, month as u64)
}

/// A small, stable shuffle (the same order all day).
pub fn shuffle<T>(items: &mut [T], seed: u64) {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    for i in (1..items.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        items.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: u64, artist: u64) -> Track {
        serde_json::from_str(&format!(r#"{{"id":{id},"title":"t{id}","user":{{"id":{artist},"username":"a{artist}"}}}}"#)).unwrap()
    }

    #[test]
    fn counts_and_hints() {
        let mut l = Listens::default();
        let now = 100 * DAY;
        for i in 0..3 {
            l.add(&track(1, 7), now - i);
        }
        assert_eq!(l.plays(1), 3);
        assert_eq!(l.suggest_like(1, false), Some(3));
        assert_eq!(l.suggest_like(1, true), None, "already liked");
        l.quiet_tracks.insert(1);
        assert_eq!(l.suggest_like(1, false), None, "dismissed");

        assert_eq!(l.suggest_follow(7, false, now), None, "3 < FOLLOW_AFTER");
        for i in 0..5 {
            l.add(&track(2, 7), now - DAY - i);
        }
        assert_eq!(l.suggest_follow(7, false, now), Some(8));
        assert_eq!(l.suggest_follow(7, true, now), None);
        // Old listens don't count towards following.
        assert_eq!(l.suggest_follow(7, false, now + 20 * DAY), None);
    }

    #[test]
    fn mixes() {
        let mut l = Listens::default();
        let now = 100 * DAY;
        l.add(&track(1, 1), now - 10);
        l.add(&track(1, 1), now - 5);
        l.add(&track(2, 2), now - 1);
        for i in 0..3 {
            l.add(&track(3, 3), now - 40 * DAY - i);
        }
        assert_eq!(l.on_repeat(now), vec![1], "two listens in 30 days");
        assert_eq!(l.rediscover(now), vec![3]);
        assert_eq!(l.seeds(now, 5, 14 * DAY), vec![1, 2]);
        let mut v: Vec<u32> = (0..20).collect();
        let mut w = v.clone();
        shuffle(&mut v, 5);
        shuffle(&mut w, 5);
        assert_eq!(v, w, "same seed, same order");
        assert_ne!(v, (0..20).collect::<Vec<_>>());
        assert_eq!(year_month(20_804), (2026, 12), "2026-12-17");
        assert_eq!(year_month(0), (1970, 1));
    }
}

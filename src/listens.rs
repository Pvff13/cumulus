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
    /// Songs marked "more like this" / "less like this" in Cumulus's mixes.
    pub more: HashMap<u64, Rated>,
    pub less: HashMap<u64, Rated>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Rated {
    pub artist_id: u64,
    /// When (unix seconds).
    pub at: u64,
}

/// An artist with this many "less like this" songs stays out of the mixes.
const LESS_ARTIST: usize = 3;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Played {
    pub title: String,
    pub artist_id: u64,
    pub artist: String,
    pub artist_url: String,
    pub artwork: Option<String>,
    pub url: String,
    pub duration_ms: u64,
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
        p.times.push(at);
        if p.times.len() > KEEP_TIMES {
            p.times.remove(0);
        }
        self.describe(track);
    }

    /// Saves the song's details, so History can list it without asking
    /// SoundCloud. Does nothing for songs you haven't listened to.
    pub fn describe(&mut self, track: &Track) {
        let Some(p) = self.tracks.get_mut(&track.id) else { return };
        p.title.clone_from(&track.title);
        p.artist_id = track.user.id;
        p.artist.clone_from(&track.user.username);
        p.artist_url.clone_from(&track.user.permalink_url);
        p.artwork = track.artwork().map(str::to_string);
        p.url.clone_from(&track.permalink_url);
        p.duration_ms = track.duration;
    }

    /// Songs logged before details were kept (up to 0.3.17).
    pub fn undescribed(&self) -> Vec<u64> {
        self.tracks.iter().filter(|(_, p)| p.url.is_empty()).map(|(id, _)| *id).collect()
    }

    /// Marks (or unmarks) "more like this". Returns whether it's now marked.
    pub fn toggle_more(&mut self, t: &Track, now: u64) -> bool {
        self.less.remove(&t.id);
        toggle(&mut self.more, t, now)
    }

    /// Marks (or unmarks) "less like this". Returns whether it's now marked.
    pub fn toggle_less(&mut self, t: &Track, now: u64) -> bool {
        self.more.remove(&t.id);
        toggle(&mut self.less, t, now)
    }

    /// Artists you've marked "less like this" repeatedly (and never "more").
    pub fn unwanted_artists(&self) -> HashSet<u64> {
        let mut count: HashMap<u64, usize> = HashMap::new();
        for r in self.less.values() {
            *count.entry(r.artist_id).or_default() += 1;
        }
        for r in self.more.values() {
            count.remove(&r.artist_id);
        }
        count.into_iter().filter(|(a, n)| *a != 0 && *n >= LESS_ARTIST).map(|(a, _)| a).collect()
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
            .filter(|(n, _, id)| *n >= 2 && !self.less.contains_key(id))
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
            .filter(|(id, p)| p.times.len() >= 3 && p.times.last().is_some_and(|t| *t < since) && !self.less.contains_key(id))
            .map(|(id, p)| (p.times.len(), *id))
            .collect();
        list.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        list.into_iter().take(50).map(|(_, id)| id).collect()
    }

    /// Songs to build a mix around: the most played of the last `window`
    /// seconds (recent listens count more) and those marked "more like this"
    /// (worth three listens), at most one per artist.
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
            .filter(|(s, _, id)| *s > 0.0 && !self.less.contains_key(id))
            .collect();
        for (id, r) in self.more.iter().filter(|(_, r)| r.at >= since) {
            match scored.iter_mut().find(|(.., i)| i == id) {
                Some(s) => s.0 += 3.0,
                None => scored.push((3.0, r.artist_id, *id)),
            }
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)));
        let mut artists = HashSet::new();
        scored.into_iter().filter(|(_, a, _)| artists.insert(*a)).take(n).map(|(.., id)| id).collect()
    }

    /// Listened to within the last `secs` seconds.
    pub fn played_within(&self, id: u64, now: u64, secs: u64) -> bool {
        self.tracks.get(&id).and_then(|p| p.times.last()).is_some_and(|t| now.saturating_sub(*t) < secs)
    }
}

impl Played {
    /// The song as a list entry, without its streams (see `Track::is_stub`).
    pub fn to_track(&self, id: u64) -> Option<Track> {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": self.title, "duration": self.duration_ms, "artwork_url": self.artwork,
            "permalink_url": self.url,
            "user": { "id": self.artist_id, "username": self.artist, "permalink_url": self.artist_url },
        }))
        .ok()
    }
}

fn toggle(set: &mut HashMap<u64, Rated>, t: &Track, now: u64) -> bool {
    if set.remove(&t.id).is_some() {
        return false;
    }
    set.insert(t.id, Rated { artist_id: t.user.id, at: now });
    true
}

/// "5 min ago", "yesterday", "3 weeks ago".
pub fn ago(at: u64, now: u64) -> String {
    let s = now.saturating_sub(at);
    let many = |n: u64, what: &str| if n == 1 { format!("1 {what} ago") } else { format!("{n} {what}s ago") };
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        86_400..172_800 => "yesterday".into(),
        172_800..1_209_600 => many(s / DAY, "day"),
        1_209_600..5_184_000 => many(s / (7 * DAY), "week"),
        5_184_000..31_536_000 => many(s / (30 * DAY), "month"),
        _ => many(s / (365 * DAY), "year"),
    }
}

/// Today's date as a number (days since 1970), for "daily" things.
pub fn today() -> u64 {
    now() / DAY
}

/// (year, month 1-12) of a day number (days since 1970).
pub fn year_month(day: u64) -> (u64, u64) {
    let (y, m, _) = date(day);
    (y, m)
}

/// Day number of an ISO date ("2026-10-21T08:30:54Z").
pub fn day_of(iso: &str) -> Option<i64> {
    let mut p = iso.get(..10)?.split('-');
    let (y, m, d): (i64, i64, i64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// "21 Dec 2026".
pub fn date_text(day: u64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (y, m, d) = date(day);
    format!("{d} {} {y}", MONTHS[m as usize - 1])
}

/// (year, month 1-12, day 1-31) of a day number (days since 1970).
pub fn date(day: u64) -> (u64, u64, u64) {
    let z = day as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year as u64, month as u64, (doy - (153 * mp + 2) / 5 + 1) as u64)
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
    fn ratings_steer_the_mixes() {
        let now = 100 * DAY;
        let mut l = Listens::default();
        l.add(&track(1, 1), now - 10);
        l.add(&track(1, 1), now - 5);
        assert!(l.toggle_more(&track(9, 9), now - 1), "a song you haven't finished yet");
        assert_eq!(l.seeds(now, 5, 14 * DAY), vec![9, 1], "worth three listens");
        assert!(l.toggle_less(&track(9, 9), now), "changes your mind");
        assert_eq!(l.seeds(now, 5, 14 * DAY), vec![1]);
        assert!(l.toggle_less(&track(1, 1), now));
        assert!(l.seeds(now, 5, 14 * DAY).is_empty() && l.on_repeat(now).is_empty());
        assert!(!l.toggle_less(&track(1, 1), now), "clicking again takes it back");
        assert_eq!(l.on_repeat(now), vec![1]);
        for id in 20..23 {
            assert!(l.unwanted_artists().is_empty());
            l.toggle_less(&track(id, 5), now);
        }
        assert!(l.unwanted_artists().contains(&5));
    }

    #[test]
    fn log_entries_become_tracks() {
        let mut l = Listens::default();
        let mut t = track(1, 7);
        l.add(&t, 50);
        assert_eq!(l.undescribed(), vec![1]);
        (t.permalink_url, t.duration) = ("https://soundcloud.com/a/b".into(), 1000);
        l.describe(&t);
        assert!(l.undescribed().is_empty());
        let back = l.tracks[&1].to_track(1).unwrap();
        assert!(back.is_stub());
        assert_eq!((back.title.as_str(), back.user.id, back.duration), ("t1", 7, 1000));
        assert_eq!(ago(0, 30), "just now");
        assert_eq!(ago(0, 7200), "2 h ago");
        assert_eq!(ago(0, 3 * DAY), "3 days ago");
        assert_eq!(date_text(20_804), "17 Dec 2026");
        assert_eq!(day_of("2026-12-17T01:02:03Z"), Some(20_804));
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

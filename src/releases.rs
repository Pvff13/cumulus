//! New release alerts: now and then, looks at the first page of your
//! SoundCloud stream for uploads (not reposts) that weren't there before.

use std::collections::HashSet;

use crate::api::models::{Activity, Page, Track};
use crate::api::{Api, ApiError};

/// Older uploads are never announced (one can turn up late, e.g. when newer
/// ones are deleted or you follow someone new).
const MAX_AGE_DAYS: i64 = 3;
/// Track ids remembered as already seen.
const KEEP: usize = 1000;

fn file() -> std::path::PathBuf {
    crate::paths::data_dir().join("releases.json")
}

/// Uploads since the last check, newest first. The very first check only
/// takes note of what's there.
pub fn check(api: &Api, me: u64) -> Result<Vec<Track>, ApiError> {
    let page: Page<Activity> = api.get("/stream?limit=50")?;
    let tracks: Vec<Track> = page.collection.into_iter().filter(|a| a.kind == "track").filter_map(|a| a.track).collect();
    let seen: Option<Vec<u64>> = std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok());
    let (fresh, seen) = compare(tracks, seen, me, (crate::listens::now() / 86_400) as i64);
    if let Ok(text) = serde_json::to_string(&seen) {
        let _ = std::fs::write(file(), text);
    }
    Ok(fresh)
}

/// (new uploads, ids to remember).
fn compare(tracks: Vec<Track>, seen: Option<Vec<u64>>, me: u64, today: i64) -> (Vec<Track>, Vec<u64>) {
    let first_time = seen.is_none();
    let mut remember = seen.unwrap_or_default();
    let mut known: HashSet<u64> = remember.iter().copied().collect();
    let mut fresh = Vec::new();
    for t in tracks {
        if !known.insert(t.id) {
            continue;
        }
        remember.push(t.id);
        // Either date: a track can be uploaded early and made public later.
        let day = [&t.created_at, &t.display_date].into_iter().flatten().filter_map(|d| crate::listens::day_of(d)).max();
        if !first_time && t.user.id != me && day.is_some_and(|d| today - d <= MAX_AGE_DAYS) {
            fresh.push(t);
        }
    }
    let extra = remember.len().saturating_sub(KEEP);
    remember.drain(..extra);
    (fresh, remember)
}

/// The notification for these tracks: (title, text).
pub fn message(tracks: &[Track]) -> (String, String) {
    match tracks {
        [t] => (format!("New from {}", t.user.username), t.title.clone()),
        _ => {
            let mut lines: Vec<String> = tracks.iter().take(3).map(|t| format!("{} – {}", t.user.username, t.title)).collect();
            if tracks.len() > 3 {
                lines.push(format!("and {} more", tracks.len() - 3));
            }
            (format!("{} new tracks from people you follow", tracks.len()), lines.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: u64, artist: u64, date: &str) -> Track {
        serde_json::from_str(&format!(
            r#"{{"id":{id},"title":"t{id}","user":{{"id":{artist},"username":"a{artist}"}},"created_at":"{date}T10:00:00Z"}}"#
        ))
        .unwrap()
    }

    #[test]
    fn announces_only_new_recent_uploads_by_others() {
        let today = crate::listens::day_of("2026-12-21").unwrap();
        let first = vec![track(1, 7, "2026-12-20")];
        let (fresh, seen) = compare(first, None, 99, today);
        assert!(fresh.is_empty(), "the first check is quiet");
        let page = vec![
            track(5, 7, "2026-12-21"),
            track(4, 99, "2026-12-21"), // your own upload
            track(3, 7, "2026-12-01"),  // old, only turned up now
            track(1, 7, "2026-12-20"),  // seen before
        ];
        let (fresh, seen) = compare(page.clone(), Some(seen), 99, today);
        assert_eq!(fresh.iter().map(|t| t.id).collect::<Vec<_>>(), [5]);
        assert!(compare(page, Some(seen), 99, today).0.is_empty(), "announced once");
        assert_eq!(message(&fresh), ("New from a7".into(), "t5".into()));
    }
}

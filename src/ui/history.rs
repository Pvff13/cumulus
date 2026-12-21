//! History: SoundCloud's own play history merged with what you listened to
//! in Cumulus (which SoundCloud doesn't record), newest first, each song once.

use std::collections::HashMap;
use std::sync::Arc;

use super::library::{FeedKind, Row};
use super::{App, Msg};
use crate::listens::Listens;

impl App {
    /// Rebuilds the merged list, after either side changed.
    pub(super) fn merge_history(&mut self) {
        let Some(feed) = self.feeds.get_mut(&FeedKind::History).filter(|f| f.started) else { return };
        let hidden = &self.hide_rules;
        merge(&mut feed.rows, feed.next.is_some(), &self.listens);
        feed.rows.retain(|r| !hidden.row(r));
    }

    /// Songs logged by older versions have no length or link yet: get those
    /// once, then History needs nothing from SoundCloud for them.
    pub(super) fn complete_listens(&mut self) {
        if std::mem::replace(&mut self.listens_completed, true) {
            return;
        }
        let ids = self.listens.undescribed();
        if ids.is_empty() {
            return;
        }
        self.spawn(move |api, send| {
            let mut found = Vec::new();
            for chunk in ids.chunks(crate::api::IDS_PER_REQUEST) {
                match api.tracks(chunk) {
                    Ok(t) => found.extend(t.into_values()),
                    Err(_) => break, // offline or busy: the rest next time
                }
            }
            send(Msg::ListenDetails(found));
        });
    }
}

/// `rows` holds SoundCloud's entries (and Cumulus's from last time). While
/// SoundCloud has more pages, only listens newer than its oldest loaded entry
/// go in, so rows never appear above what you've scrolled past.
fn merge(rows: &mut Vec<Row>, more_pages: bool, listens: &Listens) {
    rows.retain(|r| !matches!(r, Row::Track { track, .. } if track.is_stub()));
    let mut place: HashMap<u64, usize> = HashMap::new();
    let mut oldest = u64::MAX;
    for (i, r) in rows.iter().enumerate() {
        if let Row::Track { track, at, .. } = r {
            place.insert(track.id, i);
            oldest = oldest.min(at.unwrap_or(0));
        }
    }
    let from = if more_pages && !rows.is_empty() { oldest } else { 0 };
    for (id, p) in &listens.tracks {
        let Some(last) = p.times.last().copied() else { continue };
        if let Some(i) = place.get(id) {
            if let Row::Track { at, .. } = &mut rows[*i] {
                *at = (*at).max(Some(last));
            }
        } else if last >= from {
            if let Some(t) = p.to_track(*id) {
                rows.push(Row::Track { track: Arc::new(t), note: None, at: Some(last) });
            }
        }
    }
    rows.sort_by_key(|r| match r {
        Row::Track { track, at, .. } => (std::cmp::Reverse(at.unwrap_or(0)), track.id),
        _ => (std::cmp::Reverse(0), 0),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::Track;

    fn soundcloud(id: u64, at: u64) -> Row {
        let t: Track = serde_json::from_str(&format!(
            r#"{{"id":{id},"title":"t","user":{{"username":"u"}},"media":{{"transcodings":[]}}}}"#
        ))
        .unwrap();
        Row::Track { track: Arc::new(t), note: None, at: Some(at) }
    }

    fn ids(rows: &[Row]) -> Vec<u64> {
        rows.iter().filter_map(|r| if let Row::Track { track, .. } = r { Some(track.id) } else { None }).collect()
    }

    #[test]
    fn merges_newest_first_without_repeats() {
        let mut l = Listens::default();
        for (id, at) in [(1, 500), (2, 90), (3, 250)] {
            let t = serde_json::from_str(&format!(r#"{{"id":{id},"title":"t","user":{{"username":"u"}}}}"#)).unwrap();
            l.add(&t, at);
        }
        // 1 was played on SoundCloud at 100 and in Cumulus at 500.
        let mut rows = vec![soundcloud(8, 300), soundcloud(1, 100), soundcloud(9, 95)];
        merge(&mut rows, true, &l);
        assert_eq!(ids(&rows), [1, 8, 3, 9], "2 (at 90) waits for the next page");
        merge(&mut rows, false, &l);
        assert_eq!(ids(&rows), [1, 8, 3, 9, 2], "all loaded; merging again repeats nothing");
        let mut offline = Vec::new();
        merge(&mut offline, false, &l);
        assert_eq!(ids(&offline), [1, 3, 2]);
    }
}

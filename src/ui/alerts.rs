//! Notifications when someone you follow uploads a track (see `releases`),
//! and a count next to Home, which also works with notifications turned off.

use std::time::{Duration, Instant};

use eframe::egui;

use super::{App, Msg, Nav, Screen};
use crate::api::models::Track;
use crate::releases;

/// How often to look: one small request each time.
const EVERY: Duration = Duration::from_secs(30 * 60);

impl App {
    pub(super) fn check_releases(&mut self, ctx: &egui::Context) {
        if !self.release_alerts || !matches!(self.screen, Screen::SignedIn(_)) {
            return;
        }
        let every = EVERY;
        // Debug builds: CUMULUS_DEV_RELEASES=<secs> looks that often.
        #[cfg(debug_assertions)]
        let every = std::env::var("CUMULUS_DEV_RELEASES").ok().and_then(|s| s.parse().ok()).map_or(every, Duration::from_secs);
        if let Some(waited) = self.last_release_check.map(|t| t.elapsed()).filter(|w| *w < every) {
            // Wake up for it even when hidden and paused.
            ctx.request_repaint_after(every - waited);
            return;
        }
        self.last_release_check = Some(Instant::now());
        ctx.request_repaint_after(every);
        let me = self.me;
        // Offline or refused: just try again next time.
        self.spawn(move |api, send| {
            if let Ok(tracks) = releases::check(api, me) {
                if !tracks.is_empty() {
                    send(Msg::NewReleases(tracks));
                }
            }
        });
    }

    pub(super) fn new_releases(&mut self, mut tracks: Vec<Track>) {
        tracks.retain(|t| !self.hide_rules.track(t));
        if tracks.is_empty() {
            return;
        }
        // Fresh drops on Home should have them too.
        if self.home.started && !self.home.loading {
            self.load_home();
        }
        self.unseen_releases += tracks.len();
        let (title, body) = releases::message(&tracks);
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let single = (tracks.len() == 1).then(|| Box::new(tracks.remove(0)));
            let click = move || {
                let _ = tx.send(Msg::ReleaseClicked(single.clone()));
                ctx.request_repaint();
            };
            if let Err(e) = crate::notify::show(&title, &body, click) {
                crate::log::line(&format!("notification: {e}"));
            }
        });
    }

    /// The notification was clicked: the track's page, or Home (Fresh drops)
    /// when it was about several.
    pub(super) fn release_clicked(&mut self, track: Option<Box<Track>>) {
        self.set_hidden(false);
        match track {
            Some(t) => self.open_track(std::sync::Arc::new(*t)),
            None => {
                self.clear_pages();
                self.nav = Nav::Home;
            }
        }
    }
}

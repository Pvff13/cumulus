//! "What's new": a short summary of what each version added, from
//! CHANGELOG.md (built in, so it needs no connection).

use eframe::egui::{self, RichText, TextFormat, text::LayoutJob};

use super::App;
use super::theme::{accent, muted};
use crate::update::current_version;

const CHANGELOG: &str = include_str!("../../CHANGELOG.md");

struct Version<'a> {
    number: &'a str,
    /// "2026-12-21"
    date: &'a str,
    items: Vec<&'a str>,
}

fn parse(text: &str) -> Vec<Version<'_>> {
    let mut list: Vec<Version<'_>> = Vec::new();
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            let (number, date) = head.split_once(" (").unwrap_or((head, ""));
            list.push(Version { number: number.trim(), date: date.trim_end_matches([')', ' ']), items: Vec::new() });
        } else if let (Some(item), Some(v)) = (line.strip_prefix("- "), list.last_mut()) {
            v.items.push(item.trim());
        }
    }
    list
}

/// Text with **bold** parts (shown brighter).
fn rich(ui: &egui::Ui, text: &str) -> LayoutJob {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let (plain, strong) = (ui.visuals().text_color(), ui.visuals().strong_text_color());
    let mut job = LayoutJob::default();
    for (i, part) in text.split("**").enumerate() {
        let (color, font) = if i % 2 == 1 { (strong, font.clone()) } else { (plain.gamma_multiply(0.8), font.clone()) };
        job.append(part, 0.0, TextFormat { font_id: font, color, ..Default::default() });
    }
    job
}

impl App {
    /// The small button in the sidebar; accent-coloured after an update
    /// until it's been opened.
    pub(super) fn whats_new_button(&mut self, ui: &mut egui::Ui) {
        let unread = self.whats_new_seen.as_deref() != Some(current_version());
        let text = RichText::new("★ New").small();
        let text = if unread { text.color(accent()) } else { text };
        if ui.button(text).on_hover_text("What's new: a short summary of what each version added").clicked() {
            self.whats_new_open = true;
            if unread {
                self.whats_new_seen = Some(current_version().to_string());
                let mut c = crate::config::Config::load();
                c.whats_new_seen = self.whats_new_seen.clone();
                c.save();
            }
        }
    }

    pub(super) fn whats_new_window(&mut self, ctx: &egui::Context) {
        if !self.whats_new_open {
            return;
        }
        let mut close = false;
        let screen = ctx.content_rect();
        let modal = egui::Modal::new(egui::Id::unique("whats-new")).show(ctx, |ui| {
            ui.set_width(520.0_f32.min(screen.width() - 80.0));
            ui.horizontal(|ui| {
                ui.heading("What's new");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button("Close").clicked();
                });
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height((screen.height() - 200.0).max(200.0)).auto_shrink([false, true]).show(ui, |ui| {
                for (i, v) in parse(CHANGELOG).iter().enumerate() {
                    let date = crate::listens::day_of(v.date).map_or(String::new(), |d| crate::listens::date_text(d as u64));
                    let mut title = LayoutJob::default();
                    let font = egui::FontId::proportional(16.0);
                    title.append(v.number, 0.0, TextFormat { font_id: font, color: ui.visuals().strong_text_color(), ..Default::default() });
                    let small = egui::TextStyle::Small.resolve(ui.style());
                    title.append(&date, 10.0, TextFormat { font_id: small.clone(), color: muted(), ..Default::default() });
                    if v.number == current_version() {
                        title.append("you have this one", 10.0, TextFormat { font_id: small, color: accent(), ..Default::default() });
                    }
                    egui::CollapsingHeader::new(title).id_salt(v.number).default_open(i == 0).show(ui, |ui| {
                        for item in &v.items {
                            ui.horizontal_top(|ui| {
                                ui.label(RichText::new("•").color(accent()));
                                let job = rich(ui, item);
                                ui.add(egui::Label::new(job).wrap());
                            });
                        }
                        ui.add_space(6.0);
                    });
                }
                ui.add_space(4.0);
                ui.hyperlink_to(RichText::new("Full release notes on GitHub ↗").small(), "https://github.com/Pvff13/cumulus/releases");
            });
        });
        if close || modal.should_close() {
            self.whats_new_open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails when a version is about to go out without its summary.
    #[test]
    fn changelog_covers_this_version() {
        let list = parse(CHANGELOG);
        assert_eq!(list[0].number, env!("CARGO_PKG_VERSION"), "add this version to CHANGELOG.md");
        for v in &list {
            assert!(!v.items.is_empty(), "{} has no summary", v.number);
            assert!(crate::listens::day_of(v.date).is_some(), "{} has no date", v.number);
            assert!(v.items.iter().all(|i| i.matches("**").count() % 2 == 0), "unclosed bold in {}", v.number);
        }
        let order: Vec<_> = list.iter().map(|v| crate::update::parse_version(v.number)).collect();
        assert!(order.windows(2).all(|w| w[0] > w[1]), "newest first");
    }
}

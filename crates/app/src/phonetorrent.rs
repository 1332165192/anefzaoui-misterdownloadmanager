//! A torrent's page on the phone: its tabs Overview, Files, Peers and Trackers (a swipe sideways
//! goes to the next), each a list of phonekit's rows with long names wrapped, what the desktop's
//! progress window shows in its tables. A torrent's row in the phone's list opens it.

use super::*;
use crate::app::phone::Ico;
use crate::phonekit::{self as kit, Bar, Nav, Row, Trailing};

/// The page of download `id`, on tab `tab` (0 Overview, 1 Files, 2 Peers, 3 Trackers).
pub(crate) struct TorrentPage {
    pub(crate) id: u64,
    tab: usize,
}

impl TorrentPage {
    pub(crate) fn new(id: u64) -> Self {
        TorrentPage { id, tab: 0 }
    }

    /// On tab `name` (`/show phone-torrent:peers`, screenshots).
    pub(crate) fn on(mut self, name: &str) -> Self {
        self.tab = ["overview", "files", "peers", "trackers"]
            .iter()
            .position(|t| *t == name)
            .unwrap_or(0);
        self
    }
}

impl App {
    /// The torrent's details, from its run or (finished, still shared) the session.
    fn phone_torrent_details(&self, item: &Item) -> Option<crate::torrents::Details> {
        match item.live.as_ref().map(|l| &*l.dl) {
            Some(crate::model::Job::Torrent(run)) => Some(run.details()),
            _ => self
                .torrent_host
                .get()
                .zip(item.torrent.as_ref())
                .and_then(|(t, spec)| crate::torrents::details_of(&t, &spec.hash)),
        }
    }

    /// The torrent's page in `full`; true when it closes (back, or its download gone).
    pub(crate) fn phone_torrent_page(
        &mut self,
        ui: &mut Ui,
        full: egui::Rect,
        p: &mut TorrentPage,
    ) -> bool {
        let t = kit::tones();
        let Some(item) = self.items.iter().find(|i| i.id == p.id) else {
            return true;
        };
        let name = crate::i18n::isolate(&item.file_name);
        let details = self.phone_torrent_details(item);
        ui.painter().rect_filled(full, 0.0, t.surface);
        let bar = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), kit::dp::APP_BAR));
        let tabs_at = egui::Rect::from_min_size(
            pos2(full.min.x, bar.max.y),
            egui::vec2(full.width(), kit::dp::TOUCH),
        );
        let below = egui::Rect::from_min_max(pos2(full.min.x, tabs_at.max.y), full.max);
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(below));
        body.set_clip_rect(below.intersect(ui.clip_rect()));
        // The body takes a swipe sideways to the next tab.
        let swipe = ui.interact(
            below,
            egui::Id::unique(("phone-torrent-swipe", p.id)),
            egui::Sense::drag(),
        );
        let mut act: Option<Cmd> = None;
        crate::phonekit::scroll(
            &mut body,
            egui::Id::unique(("phone-torrent", p.id, p.tab)),
            egui::ScrollArea::vertical()
                .id_salt(("phone-torrent", p.id, p.tab))
                .auto_shrink([false, false]),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let row = |ui: &mut Ui, k: &str, title: &str, summary: &str, value: &str| {
                    let r = Row::new(title)
                        .summary(summary)
                        .trailing(if value.is_empty() {
                            Trailing::None
                        } else {
                            Trailing::Value(value)
                        });
                    let _ = kit::row(ui, egui::Id::unique(("phone-torrent-row", k)), &r);
                };
                let Some(d) = &details else {
                    let w = ui.available_width();
                    let (r, _) = ui.allocate_exact_size(egui::vec2(w, 320.0), egui::Sense::hover());
                    let _ = kit::empty_state(
                        ui,
                        r,
                        Ico::Magnet,
                        &name,
                        crate::i18n::t("Shown while the torrent is downloading."),
                        None,
                    );
                    return;
                };
                match p.tab {
                    0 => {
                        let st = d.stats.as_ref();
                        let done = st.map_or(item.downloaded, |s| s.done);
                        let total = st.map_or(item.size.unwrap_or(0), |s| s.total);
                        let frac = if total > 0 {
                            done as f32 / total as f32
                        } else {
                            0.0
                        };
                        let w = ui.available_width();
                        let (r, _) =
                            ui.allocate_exact_size(egui::vec2(w, 72.0), egui::Sense::hover());
                        let g = kit::layout(
                            ui,
                            &name,
                            kit::Type::TitleMedium.font(),
                            t.on_surface,
                            w - 32.0,
                            3,
                        );
                        let gh = g.size().y;
                        kit::draw_from_start(ui, g, kit::start_x(r, 16.0), r.min.y + 8.0);
                        let (r2, _) = ui.allocate_exact_size(
                            egui::vec2(w, gh.max(24.0) - 24.0 + 24.0),
                            egui::Sense::hover(),
                        );
                        let b = egui::Rect::from_min_size(
                            pos2(r2.min.x + 16.0, r2.min.y + 8.0),
                            egui::vec2(w - 32.0, 4.0),
                        );
                        kit::progress(ui, b, frac, t.primary, t.progress_track);
                        let of = crate::i18n::fmt(
                            crate::i18n::t("{done} of {size}"),
                            &[
                                ("done", &crate::i18n::ltr(&model::size(done))),
                                ("size", &crate::i18n::ltr(&model::size(total))),
                            ],
                        );
                        row(ui, "done", crate::i18n::t("Downloaded"), "", &of);
                        if let Some(s) = st {
                            row(
                                ui,
                                "down",
                                crate::i18n::t("Transfer rate"),
                                "",
                                &crate::i18n::ltr(&crate::app::phone::phone_rate(s.down_speed)),
                            );
                            row(
                                ui,
                                "up",
                                crate::i18n::t("Upload speed"),
                                "",
                                &crate::i18n::ltr(&crate::app::phone::phone_rate(s.up_speed)),
                            );
                            let peers = crate::i18n::fmt(
                                crate::i18n::t("{live} connected, {known} known"),
                                &[
                                    ("live", &crate::i18n::integer(s.peers_live as u64)),
                                    ("known", &crate::i18n::integer(s.peers_seen as u64)),
                                ],
                            );
                            row(ui, "peers", crate::i18n::t("Peers"), &peers, "");
                            row(
                                ui,
                                "sent",
                                crate::i18n::t("Uploaded"),
                                "",
                                &crate::i18n::ltr(&model::size(s.uploaded)),
                            );
                            if let Some(e) = &s.error {
                                let r = Row::new(crate::i18n::t("Error"))
                                    .summary(e)
                                    .icon(Ico::Error)
                                    .danger();
                                let _ = kit::row(ui, egui::Id::unique("phone-torrent-error"), &r);
                            }
                        }
                        let hash = item
                            .torrent
                            .as_ref()
                            .map(|t| t.hash.clone())
                            .unwrap_or_default();
                        row(
                            ui,
                            "hash",
                            crate::i18n::t("Info hash"),
                            &crate::i18n::ltr(&hash),
                            "",
                        );
                        // Its own commands, the list's: Pause or Resume, Recheck.
                        let running = item.live.is_some();
                        let (label, cmd) = if running {
                            (crate::i18n::tc("toolbar", "Stop"), Cmd::Stop)
                        } else {
                            (crate::i18n::tc("toolbar", "Resume"), Cmd::Resume)
                        };
                        let (br, _) =
                            ui.allocate_exact_size(egui::vec2(w, 72.0), egui::Sense::hover());
                        let half = (w - 48.0) / 2.0;
                        let a =
                            kit::from_start(kit::start_x(br, 16.0), br.min.y + 16.0, half, 40.0);
                        let b = kit::from_start(
                            kit::start_x(br, 32.0 + half),
                            br.min.y + 16.0,
                            half,
                            40.0,
                        );
                        if kit::button(
                            ui,
                            a,
                            egui::Id::unique("phone-torrent-go"),
                            label,
                            // Resume starts the transfer again: green; Stop tonal.
                            if running {
                                kit::Style::Tonal
                            } else {
                                kit::Style::Go
                            },
                            true,
                            false,
                        )
                        .clicked()
                        {
                            act = Some(cmd);
                        }
                        let recheck =
                            crate::chrome::plain(crate::i18n::tc("menu", "Force recheck")).0;
                        if kit::button(
                            ui,
                            b,
                            egui::Id::unique("phone-torrent-recheck"),
                            &recheck,
                            kit::Style::Outlined,
                            true,
                            false,
                        )
                        .clicked()
                        {
                            act = Some(Cmd::TorrentRecheck);
                        }
                    }
                    1 => {
                        for (k, (_, f, wanted, done)) in d.files.iter().enumerate() {
                            if f.padding {
                                continue;
                            }
                            let fname = crate::i18n::isolate(&f.path.to_string_lossy());
                            let pct = if f.size > 0 {
                                crate::i18n::percent(*done as f64 / f.size as f64, 0)
                            } else {
                                String::new()
                            };
                            let sum =
                                format!("{} · {}", crate::i18n::ltr(&model::size(f.size)), pct);
                            let r = Row::new(&fname)
                                .summary(&sum)
                                .icon(Ico::File)
                                .enabled(*wanted);
                            let _ = kit::row(ui, egui::Id::unique(("phone-torrent-file", k)), &r);
                        }
                    }
                    2 => {
                        if d.peers.is_empty() {
                            let w = ui.available_width();
                            let (r, _) =
                                ui.allocate_exact_size(egui::vec2(w, 240.0), egui::Sense::hover());
                            let _ = kit::empty_state(
                                ui,
                                r,
                                Ico::Globe,
                                crate::i18n::t("Peers"),
                                crate::i18n::t("No peers yet"),
                                None,
                            );
                        }
                        for (k, q) in d.peers.iter().enumerate() {
                            let addr = crate::i18n::ltr(&q.addr);
                            let sum = format!(
                                "{} · ↓ {} · ↑ {}",
                                q.client.clone().unwrap_or_default(),
                                crate::i18n::ltr(&model::size(q.fetched)),
                                crate::i18n::ltr(&model::size(q.uploaded))
                            );
                            let r = Row::new(&addr).summary(&sum);
                            let _ = kit::row(ui, egui::Id::unique(("phone-torrent-peer", k)), &r);
                        }
                    }
                    _ => {
                        if d.trackers.is_empty() {
                            row(
                                ui,
                                "no-trackers",
                                crate::i18n::t("None: peers come from the DHT and other peers"),
                                "",
                                "",
                            );
                        }
                        for (k, u) in d.trackers.iter().enumerate() {
                            let url = crate::i18n::ltr(u);
                            let r = Row::new(&url).icon(Ico::Link);
                            let _ =
                                kit::row(ui, egui::Id::unique(("phone-torrent-tracker", k)), &r);
                        }
                    }
                }
                ui.add_space(24.0);
            },
        );
        let labels = [
            crate::i18n::t("General"),
            crate::i18n::t("Files"),
            crate::i18n::t("Peers"),
            crate::i18n::t("Trackers"),
        ];
        if let Some(k) = kit::tabs(
            ui,
            tabs_at,
            egui::Id::unique(("phone-torrent-tabs", p.id)),
            &labels,
            p.tab,
        ) {
            p.tab = k;
        }
        match kit::swipe_tab(ui, &swipe) {
            1 => p.tab = (p.tab + 1).min(3),
            -1 => p.tab = p.tab.saturating_sub(1),
            _ => {}
        }
        let spec = Bar {
            title: &name,
            nav: Nav::Back,
            actions: &[],
            scrolled: false,
            busy: details.is_none() && item.live.is_some(),
        };
        let back = kit::app_bar(
            ui,
            bar,
            egui::Id::unique(("phone-torrent-bar", p.id)),
            &spec,
        )
        .nav;
        if let Some(c) = act {
            kit::haptic();
            let ctx = ui.ctx().clone();
            self.run(c, Some(p.id), &ctx);
        }
        back
    }
}

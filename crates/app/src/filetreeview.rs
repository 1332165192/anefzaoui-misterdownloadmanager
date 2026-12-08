//! A torrent's files as a folder tree on the desktop, with its search: Add torrent
//! (torrentdlg.rs) and Torrent → Files... (torrentfiles.rs) draw this one list over the model
//! the phone draws too ([`FileTree`], phonefiletree.rs).
//!
//! - [`FileTreeView::search`]: "Search:", the box (text, `*.srt`, `/regex/`: filematch.rs) and
//!   what it shows ("12 files match", or that a regular expression isn't valid).
//! - [`FileTreeView::list`]: the list's frame and column titles, then the rows: folders open
//!   and close, a check on every level (a folder's mixed when only some of its files are
//!   chosen; while filtering, of the files it shows), sizes on the right, and a column of the
//!   window's own (a file's progress) when it has one. The rows are the model's, flattened
//!   only when a folder opens or closes or the search changes; only those on screen are drawn.
//! - [`FileTreeView::buttons`]: Select all / Select none, or, while filtering, Select these /
//!   Leave these out (what the search shows).
//!
//! Changes to what is chosen are the model's ([`FileTree::take_changed`]).

use egui::{Rect, Ui, pos2, vec2};

use crate::phonefiletree::{FileTree, Tri};
use crate::winui::{self, ButtonKind, fill_l as fill, r, text};

const ROW: f32 = 17.0;
/// The list's column titles.
const HEAD: f32 = 20.0;

crate::theme::themed! {
    LIST_HEAD => header;
    LIST_LINE => table_line;
}

/// A column a window adds after Size: its title, English width, and a file's text (its index
/// in the torrent, whether it is chosen).
pub struct Column<'a> {
    pub title: &'a str,
    pub width: f32,
    pub cell: &'a dyn Fn(usize, bool) -> String,
}

/// The tree, its scroll and selection.
pub struct FileTreeView {
    pub tree: FileTree,
    rows: winui::RowList,
    /// The list's id (one per window).
    id: String,
    /// A double click on a file opens it (Torrent → Files... of a finished torrent); otherwise
    /// it ticks it.
    pub double_click_opens: bool,
}

impl FileTreeView {
    pub fn new(tree: FileTree, id: impl Into<String>) -> Self {
        FileTreeView {
            tree,
            rows: Default::default(),
            id: id.into(),
            double_click_opens: false,
        }
    }

    /// Another tree in the same place (a layout or name changed): the search goes on.
    pub fn replace(&mut self, mut tree: FileTree) {
        tree.query = std::mem::take(&mut self.tree.query);
        tree.apply_query();
        self.tree = tree;
        self.rows = Default::default();
    }

    /// The search row at English (`x`, `y`), `w` wide, 21 high, in a window whose origin is `o`.
    pub fn search(&mut self, ui: &mut Ui, o: egui::Pos2, x: f32, y: f32, w: f32, enabled: bool) {
        let p = ui.painter().clone();
        let ink = if enabled {
            winui::TEXT()
        } else {
            winui::TEXT_DISABLED()
        };
        // i18n: the label before a search box
        let label = crate::i18n::t("Search:");
        text(&p, o.x + x, o.y + y + 14.0, label, ink);
        let box_x = x + winui::text_width(&p, label) + 8.0;
        // What it shows, after the box: as wide as it needs, the box keeps 160 at least.
        let (status, color) = if self.tree.query_invalid() {
            (crate::filematch::invalid_text().to_owned(), winui::ERROR())
        } else if self.tree.filtering() {
            let n = self.tree.matching();
            (
                crate::i18n::tn(n, "{n} file matches", "{n} files match"),
                winui::MUTED(),
            )
        } else {
            (String::new(), winui::MUTED())
        };
        let room = (x + w - box_x - 160.0).max(0.0);
        let status_w = if status.is_empty() {
            0.0
        } else {
            (winui::text_width(&p, &status) + 12.0).min(room)
        };
        let field = r(o, box_x, y, x + w - box_x - status_w, 21.0);
        let before = self.tree.query.clone();
        let resp = winui::edit(ui, field, &mut self.tree.query, enabled, false);
        // Escape in a box with a search clears it (the window's Escape closes it otherwise).
        if enabled
            && !self.tree.query.is_empty()
            && (resp.has_focus() || resp.lost_focus())
            && winui::take_key(ui, egui::Key::Escape)
        {
            self.tree.query.clear();
            resp.request_focus();
        }
        if self.tree.query.is_empty() && !resp.has_focus() {
            let ef = winui::rect(field);
            winui::fit(
                ui,
                &p,
                ef.left() + 5.0,
                winui::baseline_in(ef.top(), ef.height()),
                crate::filematch::hint(),
                winui::MUTED(),
                ef.right() - 4.0,
                ("file-search-hint", &self.id),
            );
        }
        let _ = resp.on_hover_text(crate::filematch::help());
        if self.tree.query != before {
            self.tree.apply_query();
            // The rows are others now: from the top, nothing selected.
            self.rows.first = 0;
            self.rows.selected = None;
        }
        if !status.is_empty() {
            let (rect, cut) = winui::text_fit(
                &p,
                o.x + x + w - status_w + 8.0,
                o.y + y + 14.0,
                &status,
                color,
                o.x + x + w,
            );
            if cut {
                winui::full_on_hover(ui, rect, "file-search-status", &status);
            }
        }
    }

    /// Select all / Select none, or while filtering Select these / Leave these out, from English
    /// `x` at `y` in a window whose origin is `o`. Where they end (English x).
    pub fn buttons(&mut self, ui: &mut Ui, o: egui::Pos2, x: f32, y: f32, enabled: bool) -> f32 {
        let p = ui.painter().clone();
        let filtering = self.tree.filtering();
        let labels = if filtering {
            [
                // i18n: a torrent's files: a button that chooses every file the search shows
                "Select these",
                // i18n: a torrent's files: a button that leaves out every file the search shows
                "Leave these out",
            ]
        } else {
            ["Select all", "Select none"]
        };
        let enabled = enabled && (!filtering || self.tree.matching() > 0);
        let kind = if enabled {
            ButtonKind::Normal
        } else {
            ButtonKind::Disabled
        };
        let [a, b] = winui::buttons_from_left(
            &p,
            x,
            6.0,
            &[(labels[0], 90.0), (labels[1], 90.0)],
            160.0,
        )[..] else {
            unreachable!("two buttons")
        };
        if winui::button(ui, r(o, a.0, y, a.1, 21.0), labels[0], kind, false, None).clicked() {
            if filtering {
                self.tree.set_matching(true);
            } else {
                self.tree.select_all();
            }
        }
        if winui::button(ui, r(o, b.0, y, b.1, 21.0), labels[1], kind, false, None).clicked() {
            if filtering {
                self.tree.set_matching(false);
            } else {
                self.tree.select_none();
            }
        }
        b.0 + b.1
    }

    /// The list's frame and column titles in `list` (on screen); the rect under the titles
    /// (on screen), for the rows or a window's own state (a spinner, an empty list).
    pub fn frame(ui: &Ui, list: Rect, extra: Option<&Column>) -> Rect {
        let p = ui.painter().clone();
        winui::solid(&p, list, winui::FIELD_EDGE());
        // Laid out in English (`list` comes on screen); each part made where it is on screen.
        let list = winui::rect(list);
        let inner = list.shrink(1.0);
        p.rect_filled(winui::rect(inner), 0.0, winui::FIELD());
        let head = Rect::from_min_size(inner.min, vec2(inner.width(), HEAD));
        p.rect_filled(winui::rect(head), 0.0, LIST_HEAD());
        fill(
            &p,
            head.left(),
            head.bottom() - 1.0,
            head.right() - 1.0,
            head.bottom() - 1.0,
            LIST_LINE(),
        );
        // i18n: column title: file name
        text(
            &p,
            head.left() + 25.0,
            head.top() + 14.0,
            crate::i18n::t("Name"),
            winui::TEXT(),
        );
        let mut right = head.right() - 24.0;
        if let Some(c) = extra {
            winui::text_right(&p, right, head.top() + 14.0, c.title, winui::TEXT());
            right -= c.width;
        }
        winui::text_right(
            &p,
            right,
            head.top() + 14.0,
            // i18n: column title: file size
            crate::i18n::t("Size"),
            winui::TEXT(),
        );
        winui::rect(Rect::from_min_max(
            pos2(inner.left(), head.bottom()),
            inner.max,
        ))
    }

    /// The rows in `body` (on screen, from [`FileTreeView::frame`]). A file double-clicked when
    /// [`FileTreeView::double_click_opens`]: its index in the torrent.
    pub fn list(&mut self, ui: &mut Ui, body: Rect, extra: Option<&Column>) -> Option<usize> {
        self.tree.rows();
        let tree = &self.tree;
        let rows = tree.last_rows();
        // What a screen reader calls the tree (its rows carry each file's name).
        self.rows.name = crate::i18n::t("Files");
        let mut toggle = None;
        let mut flip_open = None;
        let id = self.id.as_str();
        // The shared row list over the body (its frame on the list's): a click selects, the
        // box, Space or a double-click on a file ticks, a double-click or the arrow opens a
        // folder, Right / Left open and close the selected one.
        let ev = winui::row_list(
            ui,
            ("file-tree", id),
            winui::rect(winui::rect(body).expand(1.0)),
            rows.len(),
            ROW,
            &mut self.rows,
            |ui, clip, k, row, look| {
                let m = rows[k];
                let top = row.top();
                let x = row.left() + 6.0 + 16.0 * f32::from(tree.depth(m));
                let file = tree.file(m);
                let name = tree.name(m);
                if file.is_none() {
                    let arrow = Rect::from_min_size(pos2(x, top), vec2(14.0, ROW));
                    let ar = ui.interact(
                        winui::rect(arrow),
                        egui::Id::unique(("file-tree-arrow", id, m)),
                        winui::pointer_only(),
                    );
                    if ar.clicked() {
                        flip_open = Some(m);
                    }
                    winui::tree_expander(clip, pos2(x + 4.0, top + 5.0), tree.is_open(m));
                }
                let state = tree.tri(m);
                let glyph = pos2(x + 16.0, top + 2.0);
                let mut on = state == Tri::All;
                let (_, bytes, _, _) = tree.counts(m);
                let size = crate::dialogs::dialog_size(bytes);
                look.name = format!("{name}, {size}");
                if winui::row_check(ui, clip, glyph, &mut on, name, ("file-tree-node", id, m)) {
                    toggle = Some(m);
                }
                if state == Tri::Some {
                    winui::row_check_mixed(clip, glyph);
                }
                let mut right = row.right() - 8.0;
                if let Some(c) = extra {
                    if let Some(i) = file {
                        let s = (c.cell)(i, state == Tri::All);
                        winui::text_right(clip, right, top + 12.0, &s, look.ink);
                    }
                    right -= c.width;
                }
                let size_w = winui::text_width(clip, &size);
                // The file's type icon (a folder's for a folder), then its name.
                let kind = match file {
                    None => crate::fileicons::Kind::Folder,
                    Some(_) => crate::fileicons::Kind::File(name),
                };
                crate::fileicons::paint_at(
                    ui,
                    clip,
                    kind,
                    pos2(glyph.x + 19.0, top + (ROW - 16.0) / 2.0),
                    16.0,
                );
                let left = glyph.x + 19.0 + crate::fileicons::INDENT;
                // A name keeps its own direction (cut inside its isolate), whole on hover.
                let shown = crate::i18n::isolate(name);
                let max = right - size_w - 12.0;
                winui::fit(
                    ui,
                    clip,
                    left,
                    top + 12.0,
                    &shown,
                    look.ink,
                    max,
                    ("file-tree-name", id, m),
                );
                let size_color = if file.is_none() && !look.selected {
                    winui::MUTED()
                } else {
                    look.ink
                };
                winui::text_right(clip, right, top + 12.0, &size, size_color);
            },
        );
        let mut open_file = None;
        if let Some(k) = ev.double_clicked {
            let m = rows[k];
            match tree.file(m) {
                None => flip_open = Some(m),
                Some(i) if self.double_click_opens => open_file = Some(i),
                Some(_) => toggle = Some(m),
            }
        }
        if let Some(k) = ev.space {
            toggle = Some(rows[k]);
        }
        if ev.focused {
            self.rows
                .type_to(ui, &self.id, rows.len(), |k| tree.name(rows[k]).to_owned());
        }
        // Right opens the selected folder, Left closes it.
        if ev.focused
            && let Some(k) = self.rows.selected.filter(|k| *k < rows.len())
            && tree.file(rows[k]).is_none()
        {
            let m = rows[k];
            let open = tree.is_open(m);
            if (winui::take_key(ui, egui::Key::ArrowRight) && !open)
                || (winui::take_key(ui, egui::Key::ArrowLeft) && open)
            {
                flip_open = Some(m);
            }
        }
        if let Some(m) = flip_open {
            self.tree.toggle_open(m);
        }
        if let Some(m) = toggle {
            self.tree.toggle(m);
        }
        open_file
    }
}

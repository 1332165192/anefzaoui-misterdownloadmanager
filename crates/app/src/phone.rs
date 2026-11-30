//! The main window in a phone's layout (Android, on a screen narrower than [`PHONE_WIDTH`]): one
//! column, as the owner's approved phone design draws it (#2133's next part). A bar at the top
//! names the page; the Downloads page shows how the downloads go (the speed, Pause all, a meter
//! of them together), the categories as chips, then the list, its rows tall enough for a finger,
//! each with its type's tile, its name and source, its progress and its own button; MDM's green
//! "Add link" floats over it; a bar at the bottom holds the four pages (Downloads, Browser,
//! Queues, Settings), the chosen one underlined in the accent. Windows open as pages over it, or
//! as sheets rising from the bottom (Add a link). Everything a command does is the desktop's
//! ([`App::run`]): only the layout differs.
//!
//! Every colour is the active theme's (`palette.rs`, its `phone.*` roles and MDM's green `go`):
//! Windows 11's light window and MDM's navy board in dark, as the phone's own light or dark
//! setting picks (`theme::update`).
//!
//! `MDM_PHONE=1` lays the main window out so on a desktop too, to look at it (a test copy's
//! window, as `MDM_ZOOM`).

use super::*;

/// Narrower than this (in points), the main window takes the phone's layout.
pub const PHONE_WIDTH: f32 = 600.0;
/// The top bar's height (a page's title and its buttons): Material's small top app bar.
const BAR_H: f32 = crate::phonekit::dp::APP_BAR;
/// The bottom bar's height: the four pages, each an icon in its indicator over its name.
const NAV_H: f32 = crate::phonekit::dp::NAV;
/// A row of the list: two lines of text and a progress bar, with room for a finger.
const ROW_H: f32 = 78.0;
/// A button a finger presses: Android's 48 dp touch target.
const TOUCH: f32 = 48.0;
/// The space around the bars' contents.
const PAD: f32 = 16.0;
/// The margin of the cards and the list from the screen's sides.
const EDGE: f32 = 12.0;

/// The width a sheet's contents can use ([`sheet`]): the window's, in the page's own points
/// (a desktop window's layout drawn on a phone is zoomed by the font scale, [`legacy_zoom`]).
pub fn sheet_width(ctx: &egui::Context) -> f32 {
    ctx.content_rect().width() / legacy_zoom()
}

/// The height a sheet's contents can use ([`sheet`]): the window's (above the soft keyboard while
/// it is up, `android.rs`), less its top bar.
pub fn sheet_height(ctx: &egui::Context) -> f32 {
    ctx.content_rect().height() / legacy_zoom() - BAR_H
}

/// How much larger a page laid out with fixed sizes (a desktop window's layout, the list's
/// rows until they are built from `phonekit`'s parts) is drawn: the font size set in Android's
/// settings, which the phone's own parts apply to their text only (`phonekit::text_scale`).
pub(crate) fn legacy_zoom() -> f32 {
    // On Android only: the desktop's look at the phone's layout (MDM_PHONE, MDM_FONT_SCALE)
    // sizes its own window from these rooms, which would shrink it.
    if cfg!(target_os = "android") {
        crate::phonekit::text_scale()
    } else {
        1.0
    }
}

/// `body` laid out in `rect` drawn `s` times larger, from `rect`'s top left (input too), in a
/// layer of its own: it gets a room `s` times smaller than `rect`.
pub(crate) fn zoomed<R>(
    ui: &mut Ui,
    id: egui::Id,
    rect: egui::Rect,
    s: f32,
    body: impl FnOnce(&mut Ui, egui::Rect) -> R,
) -> R {
    if (s - 1.0).abs() < 0.005 {
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        inner.set_clip_rect(rect.intersect(ui.clip_rect()));
        return body(&mut inner, rect);
    }
    let layer = egui::LayerId::new(ui.layer_id().order, id.with("zoomed"));
    let parent = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or(egui::emath::TSTransform::IDENTITY);
    let zoom = egui::emath::TSTransform::new(rect.min.to_vec2() * (1.0 - s), s);
    ui.ctx().set_transform_layer(layer, parent * zoom);
    ui.ctx().set_sublayer(ui.layer_id(), layer);
    let room = egui::Rect::from_min_size(rect.min, rect.size() / s);
    let mut inner = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(room));
    inner.set_clip_rect(room);
    body(&mut inner, room)
}

fn sheet_rise_key() -> egui::Id {
    egui::Id::unique("phone-sheet-rise")
}

/// The next [`sheet`] drawn rises from the bottom of the screen over the dimmed page, `height`
/// tall for its contents (Add a link, as the design has it), instead of covering the screen: a
/// handle, MDM's icon and the title over the contents; a tap above it closes it, as × does.
pub(crate) fn sheet_rise(ctx: &egui::Context, height: f32) {
    ctx.data_mut(|d| d.insert_temp(sheet_rise_key(), height));
}

/// A window on a phone (a dialog, a download's progress): a page over the whole main window,
/// as Android's apps show one, with its title in a top bar whose × closes it as the desktop
/// window's × does; or a sheet rising from the bottom ([`sheet_rise`]). It isn't an egui
/// window: those are placed and framed by egui, can be dragged, and give a screen reader's root
/// to whichever was drawn last. `body` lays out the page under the bar, in its own width
/// ([`sheet_width`]); `bg` is the window's own background, which the phone's page colour takes
/// the place of. Returns its answer, and whether × was tapped (or the dimmed page above a sheet).
pub(crate) fn sheet<R>(
    ctx: &egui::Context,
    id: egui::Id,
    title: &str,
    bg: egui::Color32,
    body: impl FnOnce(&mut Ui) -> R,
) -> (R, bool) {
    let _ = bg;
    // A desktop window's fixed layout: drawn larger by the font scale (`legacy_zoom`), in a
    // room as much smaller.
    let screen_room = ctx.content_rect();
    let s = legacy_zoom();
    let room = egui::Rect::from_min_size(screen_room.min, screen_room.size() / s);
    let zoom = egui::emath::TSTransform::new(screen_room.min.to_vec2() * (1.0 - s), s);
    let rise = ctx.data_mut(|d| d.remove_temp::<f32>(sheet_rise_key()));
    if let Some(height) = rise {
        ctx.set_transform_layer(egui::LayerId::new(egui::Order::Foreground, id), zoom);
        return rising_sheet(ctx, id, title, room, height, body);
    }
    // Opening, it comes in from the trailing side and fades in, as Android's pages do.
    let shown = entrance(ctx, id, 0.25);
    let from = screen_room.width() * 0.3 * (1.0 - shown);
    ctx.set_transform_layer(
        egui::LayerId::new(egui::Order::Foreground, id),
        egui::emath::TSTransform::from_translation(egui::vec2(
            if winui::rtl() { -from } else { from },
            0.0,
        )) * zoom,
    );
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(room.min)
        .movable(false)
        .constrain(false)
        // Opaque from its first frame: fading in, the page under it showed through it.
        .fade_in(false)
        .show(ctx, |ui| {
            ui.set_min_size(room.size());
            ui.set_max_size(room.size());
            let full = room;
            // The page takes the taps that miss its controls (the list under it gets none), and
            // is a window for a screen reader, named by its title.
            let page = ui.interact(full, id.with("page"), egui::Sense::click());
            let name = title.to_owned();
            page.widget_info(move || egui::WidgetInfo::labeled(egui::Role::Window, true, &name));
            ui.painter().rect_filled(full, 0.0, colors().phone_window);
            let _surface = winui::Surface::enter(full.min.x, full.max.x);
            let top = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), BAR_H));
            top_bar(ui, top);
            let close_at = egui::Rect::from_min_size(
                pos2(top.min.x + 4.0, top.min.y + (BAR_H - TOUCH) / 2.0),
                egui::vec2(TOUCH, TOUCH),
            );
            // A page within the window ([`sheet_back`]): ←, which goes back (as Back does).
            let back = ctx
                .data_mut(|d| d.remove_temp::<bool>(sheet_back_key()))
                .is_some();
            let tapped = bar_button(
                ui,
                close_at,
                id.with(("close", back)),
                if back { Glyph::Back } else { Glyph::Close },
                if back {
                    crate::i18n::t("Back")
                } else {
                    crate::i18n::t("Close")
                },
            );
            if tapped && back {
                ui.ctx().input_mut(|i| {
                    i.events.push(egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                });
            }
            let closed = tapped && !back;
            let tx = close_at.max.x + 4.0;
            let shown = elide(ui, title, font_bold(18.0), top.max.x - PAD - tx);
            lead_text(
                ui,
                pos2(tx, top.center().y),
                &shown,
                font_bold(18.0),
                colors().phone_text,
            );
            let below = egui::Rect::from_min_max(pos2(full.min.x, top.max.y), full.max);
            let mut rest = ui.new_child(egui::UiBuilder::new().max_rect(below));
            (body(&mut rest), closed)
        })
        .inner
}

/// [`sheet`] rising from the bottom of `room` over the dimmed page, `height` tall under its
/// handle and title (as much of the screen as it has, the rest scrolled by the body).
fn rising_sheet<R>(
    ctx: &egui::Context,
    id: egui::Id,
    title: &str,
    room: egui::Rect,
    height: f32,
    body: impl FnOnce(&mut Ui) -> R,
) -> (R, bool) {
    // The handle, MDM's icon and the title; only the handle where the window is too short for
    // the whole sheet (split screen, the keyboard up): its contents have the room, and scroll
    // in it (a finger moves them, `dialogs::scroll`) so the buttons are reached.
    let fits = height + 62.0 + 20.0 <= room.height() - 24.0;
    let head = if fits { 62.0 } else { 24.0 };
    let shown = entrance(ctx, id, 0.25);
    let total = (height + head + 20.0).min(room.height() - if fits { 24.0 } else { 4.0 });
    let top_y = room.max.y - total * shown;
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(room.min)
        .movable(false)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_min_size(room.size());
            ui.set_max_size(room.size());
            // The page behind, dimmed: a tap there closes the sheet.
            let scrim = ui.interact(room, id.with("scrim"), egui::Sense::click());
            let dim = if colors().dark { 140.0 } else { 97.0 };
            ui.painter().rect_filled(
                room,
                0.0,
                egui::Color32::from_black_alpha((dim * shown) as u8),
            );
            let panel = egui::Rect::from_min_max(pos2(room.min.x, top_y), room.max);
            let p = ui.painter();
            let shadow = egui::epaint::Shadow {
                offset: [0, -6],
                blur: 24,
                spread: 0,
                color: egui::Color32::from_black_alpha(56),
            };
            let corners = egui::CornerRadius {
                nw: 12,
                ne: 12,
                sw: 0,
                se: 0,
            };
            p.add(shadow.as_shape(panel, corners));
            p.rect_filled(panel, corners, colors().phone_sheet);
            p.hline(
                egui::Rangef::new(panel.min.x + 12.0, panel.max.x - 12.0),
                panel.min.y + 0.5,
                egui::Stroke::new(1.0, colors().phone_line),
            );
            // The sheet takes the taps that miss its controls; for a screen reader it is a
            // window named by its title.
            let page = ui.interact(panel, id.with("page"), egui::Sense::click());
            let name = title.to_owned();
            page.widget_info(move || egui::WidgetInfo::labeled(egui::Role::Window, true, &name));
            let _surface = winui::Surface::enter(room.min.x, room.max.x);
            // The handle, then MDM's icon and the title.
            p.rect_filled(
                egui::Rect::from_center_size(
                    pos2(panel.center().x, panel.min.y + 12.0),
                    egui::vec2(36.0, 4.0),
                ),
                2.0,
                colors().phone_handle,
            );
            if fits {
                let head_y = panel.min.y + 42.0;
                logo(
                    ui,
                    egui::Rect::from_center_size(
                        pos2(room.min.x + PAD + 13.0, head_y),
                        egui::vec2(26.0, 26.0),
                    ),
                );
                let tx = room.min.x + PAD + 36.0;
                let shown_title = elide(ui, title, font_bold(20.0), room.max.x - PAD - tx);
                lead_text(
                    ui,
                    pos2(tx, head_y),
                    &shown_title,
                    font_bold(20.0),
                    colors().phone_text,
                );
            }
            let below = egui::Rect::from_min_max(pos2(room.min.x, panel.min.y + head), room.max);
            let mut rest = ui.new_child(egui::UiBuilder::new().max_rect(below));
            rest.set_clip_rect(below.intersect(ui.clip_rect()));
            // (The dialog scrolls its own layout when the screen is shorter: `dialogs::scroll`.)
            let out = body(&mut rest);
            let outside = scrim.clicked()
                && !scrim
                    .interact_pointer_pos()
                    .is_some_and(|p| panel.contains(p));
            (out, outside)
        })
        .inner
}

/// How far the entrance of what `id` names has come, from 0 to 1, eased out (fast, then
/// settling) over `secs`: counted from the first pass it is drawn in after one it wasn't, so it
/// plays each time it opens. Asks for the frames it needs.
fn entrance(ctx: &egui::Context, id: egui::Id, secs: f64) -> f32 {
    let now = ctx.input(|i| i.time);
    let pass = ctx.cumulative_pass_nr();
    let key = id.with("entrance");
    let since = match ctx.data(|d| d.get_temp::<(f64, u64)>(key)) {
        Some((since, last)) if last + 1 >= pass => since,
        _ => now,
    };
    ctx.data_mut(|d| d.insert_temp(key, (since, pass)));
    let t = ((now - since) / secs).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    1.0 - (1.0 - t).powi(3)
}

/// A big button's height on a phone's page ([`button_rects`]): 40 points, a finger's.
pub(crate) const BUTTON_H: f32 = 40.0;

/// Where a phone's page puts its `n` buttons, from English y `top` of a page `width` wide (both
/// relative to the page's origin `o`, as `winui::r` takes them): big buttons across the page,
/// the first alone on its row when `lead` (the page's main action), the rest two by two. The
/// screen rects in the buttons' order, and the height the rows take.
pub(crate) fn button_rects(
    o: Pos2,
    top: f32,
    width: f32,
    n: usize,
    lead: bool,
) -> (Vec<egui::Rect>, f32) {
    const MARGIN: f32 = 11.0;
    const GAP: f32 = 8.0;
    let full = width - 2.0 * MARGIN;
    let half = (full - GAP) / 2.0;
    let mut rects = Vec::with_capacity(n);
    let mut y = top;
    let mut k = 0;
    if lead && n > 0 {
        rects.push(winui::r(o, MARGIN, y, full, BUTTON_H));
        y += BUTTON_H + GAP;
        k = 1;
    }
    while k < n {
        if k + 1 < n {
            rects.push(winui::r(o, MARGIN, y, half, BUTTON_H));
            rects.push(winui::r(o, MARGIN + half + GAP, y, half, BUTTON_H));
            k += 2;
        } else {
            rects.push(winui::r(o, MARGIN, y, full, BUTTON_H));
            k += 1;
        }
        y += BUTTON_H + GAP;
    }
    (rects, (y - GAP - top).max(0.0))
}

/// How much taller a window is on a phone for `rows` rows of big buttons ([`button_rects`])
/// where the desktop has one row of 21 pt buttons; nothing elsewhere.
pub(crate) fn phone_buttons_extra(ctx: &egui::Context, rows: usize) -> f32 {
    if active(ctx) {
        rows as f32 * (BUTTON_H + 8.0) - 21.0
    } else {
        0.0
    }
}

/// A window's two buttons: big across its `width` from English y `top` on a phone ([`button_rects`]),
/// the desktop's `a` and `b` elsewhere.
pub(crate) fn pair_or(
    ctx: &egui::Context,
    o: Pos2,
    top: f32,
    width: f32,
    a: egui::Rect,
    b: egui::Rect,
) -> (egui::Rect, egui::Rect) {
    if active(ctx) {
        let (r, _) = button_rects(o, top, width, 2, false);
        (r[0], r[1])
    } else {
        (a, b)
    }
}

/// The width a window lays itself out in: the phone's page's on a phone (its controls take the
/// room it has), `desktop` elsewhere.
pub(crate) fn layout_width(ctx: &egui::Context, desktop: f32) -> f32 {
    if active(ctx) {
        sheet_width(ctx)
    } else {
        desktop
    }
}

/// A page laid out wider than the phone (a desktop window's layout: Download video, the
/// Scheduler...) drawn smaller to fit its width, so every control and button is on the screen:
/// in a layer of its own, scaled (input too) from the top left of `ui`'s room. `width` is the
/// layout's; `body` gets a room that wide, and as much taller as it was made smaller.
pub(crate) fn fitted<R>(
    ui: &mut Ui,
    id: egui::Id,
    width: f32,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    let view = ui.max_rect();
    let s = (view.width() / width).min(1.0);
    if s > 0.995 {
        return body(ui);
    }
    let layer = egui::LayerId::new(ui.layer_id().order, id.with("fitted"));
    let parent = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or(egui::emath::TSTransform::IDENTITY);
    let fit = egui::emath::TSTransform::new(view.min.to_vec2() * (1.0 - s), s);
    let to_screen = parent * fit;
    ui.ctx().set_transform_layer(layer, to_screen);
    ui.ctx().set_sublayer(ui.layer_id(), layer);
    let room = egui::Rect::from_min_size(view.min, view.size() / s);
    let mut inner = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(room));
    inner.set_clip_rect(room);
    ui.ctx().data_mut(|d| d.insert_temp(fit_key(), to_screen));
    let out = body(&mut inner);
    ui.ctx()
        .data_mut(|d| d.remove::<egui::emath::TSTransform>(fit_key()));
    out
}

fn fit_key() -> egui::Id {
    egui::Id::unique("phone-fitted")
}

/// `p`, a point of the page being drawn, on the screen: scaled with it while it is drawn
/// smaller ([`fitted`]); for what is drawn in a layer of its own over it (a drop-down's list).
pub(crate) fn to_screen(ctx: &egui::Context, p: Pos2) -> Pos2 {
    ctx.data(|d| d.get_temp::<egui::emath::TSTransform>(fit_key()))
        .map_or(p, |t| t * p)
}

fn sheet_back_key() -> egui::Id {
    egui::Id::unique("phone-sheet-back")
}

/// The next [`sheet`] drawn shows ← instead of ×: a page within its window (an Options
/// section's), which goes back to where it came from (it gets Escape, as from Back).
pub(crate) fn sheet_back(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(sheet_back_key(), true));
}

/// Whether the main window takes the phone's layout now.
pub fn active(ctx: &egui::Context) -> bool {
    (cfg!(target_os = "android") && ctx.content_rect().width() < PHONE_WIDTH) || preview()
}

/// `MDM_PHONE` is set (the phone's layout looked at on a desktop): read once, as it is asked
/// by every window on every frame.
fn preview() -> bool {
    static PREVIEW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PREVIEW.get_or_init(|| std::env::var_os("MDM_PHONE").is_some())
}

fn colors() -> &'static crate::palette::Palette {
    crate::theme::colors()
}

/// The phone's text sizes: Android's body (16) and caption (13) sizes, in MDM's own font.
pub(crate) fn font(size: f32) -> egui::FontId {
    egui::FontId::new(size, winui::tahoma().family)
}

pub(crate) fn font_bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, winui::tahoma_bold().family)
}

/// A full-screen page over the tabs (the page stack: Back, or its top bar's back arrow, pops
/// it; what floats over it closes first).
pub(crate) enum PhonePage {
    /// The phone's parts, each drawn as the pages use it: their review page (`/show
    /// phone-parts`, screenshots and tests).
    Parts(Box<crate::phonekit::Parts>),
}

impl PhonePage {
    /// Its name, for its entrance's animation.
    fn key(&self) -> &'static str {
        match self {
            PhonePage::Parts(_) => "parts",
        }
    }

    /// Back on it: true when something over it closed (it stays).
    fn back(&mut self) -> bool {
        match self {
            PhonePage::Parts(p) => p.back(),
        }
    }

    /// It drawn in `full`; true when its back arrow was tapped.
    fn show(&mut self, ui: &mut Ui, full: egui::Rect) -> bool {
        match self {
            PhonePage::Parts(p) => p.show(ui, full),
        }
    }
}

/// What opens the phone's browser (its own work, `set_browser`): given once, by the browser.
type BrowserOpener = Box<dyn Fn(Option<String>) + Send + Sync>;
static BROWSER: std::sync::OnceLock<BrowserOpener> = std::sync::OnceLock::new();

/// The phone's browser hands MDM how to open it (once, at its start): the bottom bar's Browser
/// then calls it instead of showing the Browser page. False when one was given already.
#[allow(dead_code)]
pub(crate) fn set_browser(open: BrowserOpener) -> bool {
    BROWSER.set(open).is_ok()
}

/// The phone's browser opened, on `url` (None: where it was, or its home page): the bottom
/// bar's Browser destination, and whatever else opens a page in it. False while there is no
/// browser yet (the Browser page then says it is coming).
pub(crate) fn open_browser(url: Option<String>) -> bool {
    match BROWSER.get() {
        Some(open) => {
            open(url);
            true
        }
        None => false,
    }
}

/// The four pages of the bottom bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Downloads,
    /// A placeholder until the phone's browser comes (its own work).
    Browser,
    Queues,
    Settings,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Downloads, Tab::Browser, Tab::Queues, Tab::Settings];

    /// Its name in the bottom bar.
    fn label(self) -> &'static str {
        match self {
            Tab::Downloads => crate::i18n::t("Downloads"),
            // i18n: the phone's bottom bar: the page of the app's own web browser
            Tab::Browser => crate::i18n::t("Browser"),
            Tab::Queues => crate::i18n::t("Queues"),
            // i18n: the phone's bottom bar: the page of the app's settings
            Tab::Settings => crate::i18n::t("Settings"),
        }
    }

    fn icon(self) -> Ico {
        match self {
            Tab::Downloads => Ico::Download,
            Tab::Browser => Ico::Globe,
            Tab::Queues => Ico::Queues,
            Tab::Settings => Ico::Sliders,
        }
    }

    /// Its name for `/show phone-tab:<name>` (tests, screenshots).
    pub(crate) fn named(name: &str) -> Option<Tab> {
        match name {
            "downloads" => Some(Tab::Downloads),
            "browser" => Some(Tab::Browser),
            "queues" => Some(Tab::Queues),
            "settings" => Some(Tab::Settings),
            _ => None,
        }
    }
}

/// The page shown (kept with the window's memory, not in the app's settings).
fn tab_id() -> egui::Id {
    egui::Id::unique("phone-tab")
}

fn current_tab(ctx: &egui::Context) -> Tab {
    ctx.data(|d| d.get_temp::<Tab>(tab_id()))
        .unwrap_or_default()
}

/// Shows page `tab` (the bottom bar's buttons, Back, `/show phone-tab:…`).
pub(crate) fn set_tab(ctx: &egui::Context, tab: Tab) {
    ctx.data_mut(|d| d.insert_temp(tab_id(), tab));
    ctx.request_repaint();
}

/// A row of the Settings page: its label, its value (none: empty), what it opens.
type SettingRow<'a> = (&'a str, String, Setting, Ico);

/// What a row of the Settings page opens.
#[derive(Clone, Copy)]
enum Setting {
    Cmd(Cmd),
    /// Options, open on this page (`options::Options::on_page`).
    Options(usize),
    /// The themes, in the menu sheet.
    Look,
    /// The privacy policy, in the browser (`help::open_privacy`).
    Privacy,
}

impl App {
    /// The main window in the phone's layout ([`active`]): the page the bottom bar has chosen,
    /// the bar, and a menu sheet over them when one is open.
    pub(super) fn paint_phone(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // The content rect: the window less the system bars, the cutout and the keyboard (the
        // panel itself fills the whole window, drawn edge to edge).
        let full = ui.max_rect().intersect(ui.ctx().content_rect());
        let _surface = winui::Surface::enter(full.min.x, full.max.x);
        let mut chosen: Option<(Cmd, Option<u64>)> = None;
        let tones = crate::phonekit::tones();
        // Edge to edge: the page's colour behind the status bar and the cutout, the navigation
        // bar's behind the gesture area (the content stays out of them, android.rs).
        let screen = ctx.viewport_rect();
        let back = ctx.layer_painter(egui::LayerId::background());
        back.rect_filled(screen, 0.0, tones.surface);
        back.rect_filled(
            egui::Rect::from_min_max(pos2(screen.min.x, full.max.y), screen.max),
            0.0,
            tones.container,
        );
        ui.painter().rect_filled(full, 0.0, colors().phone_window);
        let nav = egui::Rect::from_min_max(pos2(full.min.x, full.max.y - NAV_H), full.max);
        let page = egui::Rect::from_min_max(full.min, pos2(full.max.x, nav.min.y));
        let tab = current_tab(&ctx);
        // Back, in order: what floats over a page of the stack (its dialog, its sheet), then the
        // page itself; a desktop window's page over everything takes its own Back (Esc).
        let legacy = crate::crash::other_windows();
        if !legacy && !self.phone_pages.is_empty() && self.popup.is_none() {
            let back = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            if back {
                let closed = self.phone_pages.last_mut().is_some_and(|p| p.back());
                if !closed {
                    self.phone_pages.pop();
                }
            }
        }
        // A page of the stack over the tabs: drawn alone once it has come in (the tab under
        // it only while it slides in).
        if let Some(top) = self.phone_pages.last_mut() {
            let shown =
                crate::phonekit::opening(&ctx, egui::Id::unique(("phone-page", top.key())), 0.3);
            if shown >= 1.0 {
                if top.show(ui, full) {
                    self.phone_pages.pop();
                }
                self.phone_snackbar(ui, full);
                return;
            }
        }
        // The Queues page shows a queue; the Downloads page never does.
        match tab {
            Tab::Queues if !matches!(self.view, View::Queue(_)) => self.view = View::Queue(0),
            Tab::Downloads if matches!(self.view, View::Queue(_)) => self.view = View::All,
            _ => {}
        }
        let picking = match tab {
            Tab::Downloads | Tab::Queues => {
                self.phone_downloads(ui, page, tab == Tab::Queues, &mut chosen)
            }
            Tab::Browser => {
                browser_page(ui, page);
                false
            }
            Tab::Settings => {
                match self.settings_page(ui, page) {
                    Some(Setting::Cmd(c)) => chosen = Some((c, None)),
                    Some(Setting::Options(n)) => {
                        self.run(Cmd::Options, None, &ctx);
                        self.options = self.options.take().map(|o| o.on_page(n));
                    }
                    Some(Setting::Look) => self.open_phone_menu(Popup::PhoneLook, vec![0], &ctx),
                    Some(Setting::Privacy) => crate::help::open_privacy(),
                    None => {}
                }
                false
            }
        };

        // The bottom bar: the four pages; in selection mode, the commands for the downloads
        // picked.
        if picking {
            let picked_items = self.chosen(None);
            let running = picked_items.iter().any(|i| i.live.is_some());
            let resumable = picked_items.iter().any(|i| i.can_start());
            let deletable = picked_items.iter().any(|i| i.live.is_none());
            let buttons: [(Icon, &str, bool, Cmd); 3] = [
                (
                    Icon::Resume,
                    crate::i18n::tc("toolbar", "Resume"),
                    resumable,
                    Cmd::Resume,
                ),
                (
                    Icon::Stop,
                    crate::i18n::tc("toolbar", "Stop"),
                    running,
                    Cmd::Stop,
                ),
                (
                    Icon::Delete,
                    crate::i18n::tc("toolbar", "Delete"),
                    deletable,
                    Cmd::Remove,
                ),
            ];
            bar_back(ui, nav);
            let w = nav.width() / buttons.len() as f32;
            for (k, (icon, label, enabled, cmd)) in buttons.into_iter().enumerate() {
                let at = egui::Rect::from_min_size(
                    pos2(nav.min.x + w * k as f32, nav.min.y),
                    egui::vec2(w, NAV_H),
                );
                if bottom_button(ui, at, icon, label, enabled) {
                    chosen = Some((cmd, None));
                }
            }
        } else if let Some(t) = nav_bar(ui, nav, tab) {
            // Browser: the phone's browser when there is one, else its page.
            if t != Tab::Browser || !open_browser(None) {
                set_tab(&ctx, t);
            }
        }
        // Back on another page than Downloads goes to Downloads (a menu over it closes first,
        // and a desktop window's page over it takes Back itself).
        if tab != Tab::Downloads
            && self.popup.is_none()
            && !legacy
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            set_tab(&ctx, Tab::Downloads);
        }

        // A row's menu, the "more" menu, a chip's: the desktop's entries, in a sheet from the
        // bottom with rows a finger can hit ([`menu_sheet`]).
        if let Some((kind, _, serial)) = self.popup {
            // Closing, it slides down for a moment (taking no touches); what was chosen runs
            // at once.
            let leave_key = egui::Id::unique(("phone-menu-leave", serial));
            let now = ctx.input(|i| i.time);
            let leaving = ctx
                .data(|d| d.get_temp::<f64>(leave_key))
                .map(|since| ((now - since) / MENU_LEAVE) as f32);
            if leaving.is_some_and(|t| t >= 1.0) {
                self.popup = None;
                ctx.data_mut(|d| d.remove::<f64>(leave_key));
                ctx.request_repaint();
            } else {
                let (entries, target) = self.popup_entries(kind);
                let leave = |ctx: &egui::Context| {
                    ctx.data_mut(|d| d.insert_temp(leave_key, now));
                    ctx.request_repaint();
                };
                match menu_sheet(ui, full, &entries, serial, leaving.unwrap_or(0.0)) {
                    PopupResult::Open | PopupResult::Neighbor(_) => {}
                    PopupResult::Chosen(c) => {
                        chosen = Some((c, target));
                        leave(&ctx);
                    }
                    PopupResult::Dismissed => leave(&ctx),
                }
            }
        }
        // Pause all: what it paused can be resumed from its snackbar (Undo).
        if let Some((Cmd::StopAll, None)) = chosen {
            let running: Vec<u64> = self
                .items
                .iter()
                .filter(|i| i.live.is_some())
                .map(|i| i.id)
                .collect();
            if !running.is_empty() {
                crate::phonekit::haptic();
                self.phone_snack = Some(crate::phonekit::Snack::new(
                    crate::i18n::tn(
                        running.len() as u64,
                        // i18n: the phone's message after Pause all, with Undo
                        "{n} download paused",
                        "{n} downloads paused",
                    ),
                    // i18n: the phone's message's button that undoes what was just done
                    Some(crate::i18n::t("Undo").to_owned()),
                    running,
                ));
            }
        }
        if let Some((Cmd::AddUrl, None)) = chosen {
            crate::phonekit::haptic();
        }
        if let Some((c, target)) = chosen {
            self.run(c, target, &ctx);
        }
        // A page of the stack sliding in over the tab.
        if let Some(top) = self.phone_pages.last_mut() {
            let shown =
                crate::phonekit::opening(&ctx, egui::Id::unique(("phone-page", top.key())), 0.3);
            let from = full.width() * 0.25 * (1.0 - shown);
            let dx = if winui::rtl() { -from } else { from };
            let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("phone-page-in"));
            ctx.set_transform_layer(
                layer,
                egui::emath::TSTransform::from_translation(egui::vec2(dx, 0.0)),
            );
            let mut over = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(full));
            over.multiply_opacity(shown);
            if top.show(&mut over, full) {
                self.phone_pages.pop();
            }
        } else {
            self.phone_snackbar(ui, page);
        }
    }

    /// The snackbar over the bottom of `above`, while there is one; its Undo resumes what Pause
    /// all paused.
    fn phone_snackbar(&mut self, ui: &mut Ui, above: egui::Rect) {
        let Some(mut snack) = self.phone_snack.take() else {
            return;
        };
        match crate::phonekit::snackbar(ui, above, &mut snack) {
            crate::phonekit::SnackOut::Shown => self.phone_snack = Some(snack),
            crate::phonekit::SnackOut::Gone => {}
            crate::phonekit::SnackOut::Action => {
                let ctx = ui.ctx().clone();
                for id in snack.ids {
                    if self.items.iter().any(|i| i.id == id && i.can_start()) {
                        self.run(Cmd::Resume, Some(id), &ctx);
                    }
                }
            }
        }
    }

    /// The menu sheet with `kind`'s entries, opened on the submenu at `path` (empty: its top),
    /// where going back closes it.
    fn open_phone_menu(&mut self, kind: Popup, path: Vec<usize>, ctx: &egui::Context) {
        let at = ctx.content_rect().center();
        self.open_popup_asked(kind, at, ctx);
        if let Some((_, _, serial)) = self.popup {
            let base = path.len();
            ctx.data_mut(|d| {
                d.insert_temp(egui::Id::unique(("phone-menu-path", serial)), path);
                d.insert_temp(egui::Id::unique(("phone-menu-base", serial)), base);
            });
        }
    }

    /// The Downloads page (or the Queues page, `queues`) in `page`: its top bar, how the
    /// downloads go, the views as chips, the list and Add link. Whether the list is in
    /// selection mode (the bottom bar then holds its commands).
    fn phone_downloads(
        &mut self,
        ui: &mut Ui,
        page: egui::Rect,
        queues: bool,
        chosen: &mut Option<(Cmd, Option<u64>)>,
    ) -> bool {
        let ctx = ui.ctx().clone();
        let top = egui::Rect::from_min_size(page.min, egui::vec2(page.width(), BAR_H));
        // Under the top app bar, the card, the chips and the list keep their fixed layout until
        // they are built from phonekit's parts: drawn larger by the font scale, as a whole.
        let body = egui::Rect::from_min_max(pos2(page.min.x, top.max.y), page.max);
        let outer = ui;
        let (ids, mut picking) = zoomed(
            outer,
            egui::Id::unique(("phone-body", queues)),
            body,
            legacy_zoom(),
            |ui, page| {
                let summary = egui::Rect::from_min_size(
                    pos2(page.min.x + EDGE, page.min.y + 12.0),
                    egui::vec2(page.width() - 2.0 * EDGE, SUMMARY_H),
                );
                let chips = egui::Rect::from_min_size(
                    pos2(page.min.x, summary.max.y + 10.0),
                    egui::vec2(page.width(), 36.0),
                );
                let card = egui::Rect::from_min_max(
                    pos2(page.min.x + EDGE, chips.max.y + 10.0),
                    pos2(page.max.x - EDGE, page.max.y),
                );
                if let Some(c) = self.summary_card(ui, summary, queues) {
                    *chosen = Some((c, None));
                }
                if let Some(view) = self.chips(ui, chips, queues) {
                    self.view = view;
                }

                // The list.
                let (ids, rows) = self.list_rows();
                self.selection.retain(&ids);
                // Selection mode (a long press starts it), as Android's lists have it; out of it nothing
                // stays picked: a tap opens, and the commands act on what they name.
                let mut picking = ctx
                    .data(|d| d.get_temp::<bool>(picking_id()))
                    .unwrap_or(false);
                if picking && self.selection.ids().is_empty() {
                    picking = false;
                }
                if !picking && !self.selection.ids().is_empty() && self.popup.is_none() {
                    self.selection.apply(crate::selection::Pick::Clear, &ids);
                }
                let (selected, _) = self.selection.rows(&ids);
                if self.list_view != self.view {
                    self.list.scroll = 0.0;
                    self.list_view = self.view;
                }
                let shown: Vec<PhoneRow> = ids
                    .iter()
                    .zip(&rows)
                    .map(|(id, row)| match self.items.iter().find(|i| i.id == *id) {
                        Some(item) => PhoneRow::of(item, row),
                        None => PhoneRow::bare(row),
                    })
                    .collect();
                let screen_card = winui::rect(card);
                {
                    let p = ui.painter();
                    let corners = egui::CornerRadius {
                        nw: 8,
                        ne: 8,
                        sw: 0,
                        se: 0,
                    };
                    p.rect_filled(screen_card, corners, colors().phone_surface);
                    p.rect_stroke(
                        screen_card,
                        corners,
                        egui::Stroke::new(1.0, colors().phone_line),
                        egui::StrokeKind::Inside,
                    );
                }
                let inner = screen_card.shrink(1.0);
                let mut list = ui.new_child(egui::UiBuilder::new().max_rect(inner));
                list.set_clip_rect(inner.intersect(ui.clip_rect()));
                let touch = phone_list(&mut list, &shown, &selected, picking);
                if let Some((i, held)) = touch.tapped {
                    if picking {
                        // A tap (or a long press) adds the row or takes it away.
                        self.selection
                            .apply(crate::selection::Pick::Toggle(i), &ids);
                    } else if held {
                        // A long press picks the row and starts selection mode.
                        self.selection.apply(crate::selection::Pick::Only(i), &ids);
                        picking = true;
                    } else {
                        // A tap opens it, as Android's lists do: a download that isn't done shows its
                        // details (its progress page), a finished one opens its file.
                        self.open_item(ids[i]);
                    }
                }
                if let Some((i, at)) = touch.menu {
                    // A right-click (the desktop's preview): its menu, as on the desktop.
                    if !selected.get(i).copied().unwrap_or(false) {
                        self.selection.apply(crate::selection::Pick::Only(i), &ids);
                    }
                    self.open_popup_asked(Popup::Item(Some(ids[i])), at, &ctx);
                }
                if let Some((i, act)) = touch.action {
                    let cmd = match act {
                        RowState::Running => Cmd::Stop,
                        RowState::Stopped => Cmd::Resume,
                        RowState::Done => Cmd::OpenFolder,
                    };
                    *chosen = Some((cmd, Some(ids[i])));
                }
                // Back ends selection mode (a menu over it closes first).
                if picking
                    && self.popup.is_none()
                    && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                {
                    picking = false;
                    self.selection.apply(crate::selection::Pick::Clear, &ids);
                }
                if ids.is_empty()
                    && let Some(cmd) = self.empty_state(ui, inner)
                {
                    *chosen = Some((cmd, None));
                }
                // MDM's green Add link over the list's end (not while picking).
                if !picking {
                    // i18n: the phone's main button: add a download by its address (opens Add a link)
                    let label = crate::i18n::t("Add link");
                    let text_w = ui
                        .painter()
                        .layout_no_wrap(label.to_owned(), font_bold(16.0), colors().go_ink)
                        .size()
                        .x;
                    let w = 14.0 + 22.0 + 8.0 + text_w + 18.0;
                    let at = egui::Rect::from_min_size(
                        pos2(page.max.x - 16.0 - w, page.max.y - 16.0 - 56.0),
                        egui::vec2(w, 56.0),
                    );
                    if add_link_button(ui, at, label) {
                        *chosen = Some((Cmd::AddUrl, None));
                    }
                }
                (ids, picking)
            },
        );
        let ui = outer;

        // The top bar: MDM's icon and the page's name, search and the rest of the commands;
        // in selection mode how many are picked, Select all and their menu.
        top_bar(ui, top);
        let side = TOUCH;
        let y0 = top.min.y + (BAR_H - side) / 2.0;
        let more_at =
            egui::Rect::from_min_size(pos2(top.max.x - 6.0 - side, y0), egui::vec2(side, side));
        let second_at = more_at.translate(egui::vec2(-side, 0.0));
        let lead_at = egui::Rect::from_min_size(pos2(top.min.x + 4.0, y0), egui::vec2(side, side));
        let picked_n = self.selection.ids().len() as u64;
        // Search: the file names that have what is typed (the desktop's File Name filter).
        let mut searching = !picking
            && ctx
                .data(|d| d.get_temp::<bool>(search_id()))
                .unwrap_or(false);
        if picking || searching {
            if bar_button(
                ui,
                lead_at,
                ("phone-lead", picking, searching),
                Glyph::Close,
                crate::i18n::t("Close"),
            ) {
                if picking {
                    picking = false;
                    self.selection.apply(crate::selection::Pick::Clear, &ids);
                } else {
                    searching = false;
                }
            }
        } else {
            logo(
                ui,
                egui::Rect::from_center_size(
                    pos2(top.min.x + PAD + 15.0, top.center().y),
                    egui::vec2(30.0, 30.0),
                ),
            );
        }
        let tx = if picking || searching {
            lead_at.max.x + 4.0
        } else {
            top.min.x + PAD + 40.0
        };
        if searching {
            let mut query = match self.list.filters.first() {
                Some(Some(list::Filter::Text(t))) => t.clone(),
                _ => String::new(),
            };
            let field = winui::rect(egui::Rect::from_min_max(
                pos2(tx, top.min.y + 12.0),
                pos2(top.max.x - PAD, top.max.y - 12.0),
            ));
            let edit = ui.put(
                field,
                egui::TextEdit::singleline(&mut query)
                    .font(crate::phonekit::Type::BodyLarge.font())
                    .text_color(colors().phone_text)
                    .frame(egui::Frame::NONE)
                    .hint_text(crate::i18n::t("Find"))
                    .id(egui::Id::unique("phone-search-box")),
            );
            if ctx
                .data_mut(|d| d.remove_temp::<bool>(search_id().with("focus")))
                .is_some()
            {
                edit.request_focus();
            }
            ui.painter().hline(
                field.x_range(),
                field.max.y,
                egui::Stroke::new(2.0, colors().phone_accent),
            );
            set_name_filter(&mut self.list, &query);
        } else {
            let title = if picking {
                crate::i18n::tn(picked_n, "{n} selected", "{n} selected")
            } else if queues {
                crate::i18n::t("Queues").to_owned()
            } else {
                crate::i18n::t("Downloads").to_owned()
            };
            bar_title(ui, top, tx, &title, second_at.min.x - 4.0 - tx);
        }
        if picking
            && bar_button(
                ui,
                second_at,
                "phone-select-all",
                Glyph::SelectAll,
                crate::i18n::t("Select all"),
            )
        {
            self.selection.apply(crate::selection::Pick::All, &ids);
        }
        if !picking && !searching {
            // i18n: the phone's top bar: a button that searches the downloads by name
            if bar_button(
                ui,
                second_at,
                "phone-search",
                Glyph::Search,
                crate::i18n::t("Search downloads"),
            ) {
                searching = true;
                ctx.data_mut(|d| d.insert_temp(search_id().with("focus"), true));
            }
            // ⋮: the rest of the commands (sorting first).
            // i18n: the phone's top bar: the button that opens the menu of the other commands
            if bar_button(
                ui,
                more_at,
                "phone-more",
                Glyph::More,
                crate::i18n::t("More options"),
            ) {
                self.open_phone_menu(Popup::PhoneMore, Vec::new(), &ctx);
            }
        }
        // ⋮ in selection mode: the picked downloads' menu.
        if picking
            && bar_button(
                ui,
                more_at,
                "phone-picked-more",
                Glyph::More,
                crate::i18n::t("More options"),
            )
        {
            let at = winui::rect(more_at).left_bottom();
            // (A picked download's menu acts on every one picked.)
            self.open_popup_asked(Popup::Item(self.selection.ids().first().copied()), at, &ctx);
        }
        // Back ends the search (a menu over it closes first), and the search ends with it.
        if searching
            && self.popup.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            searching = false;
        }
        if !searching
            && ctx
                .data(|d| d.get_temp::<bool>(search_id()))
                .unwrap_or(false)
        {
            set_name_filter(&mut self.list, "");
        }
        ctx.data_mut(|d| d.insert_temp(search_id(), searching));
        ctx.data_mut(|d| d.insert_temp(picking_id(), picking));
        picking
    }

    /// The card of how the downloads go, at English `at`: the speed of the running ones
    /// together, Pause all (on the Queues page: Start or Stop the queue shown), a meter of
    /// the unfinished downloads together, and a line of how many run, how many are paused, how
    /// far they are and how long is left. The command its button asks for.
    fn summary_card(&self, ui: &mut Ui, at: egui::Rect, queues: bool) -> Option<Cmd> {
        let p = ui.painter().clone();
        card(&p, winui::rect(at));
        let live: Vec<&Item> = self.items.iter().filter(|i| i.live.is_some()).collect();
        // From +0.0: an empty f64 sum is -0.0, shown "-0.000 KB/sec" while nothing runs.
        let speed = live.iter().map(|i| i.rate()).fold(0.0, |a, b| a + b);
        let unfinished: Vec<&Item> = self
            .items
            .iter()
            .filter(|i| i.status != model::Status::Complete)
            .collect();
        let paused = unfinished.iter().filter(|i| i.live.is_none()).count();
        let (got, of) = unfinished
            .iter()
            .filter_map(|i| i.size.map(|s| (i.downloaded.min(s), s)))
            .fold((0u64, 0u64), |(a, b), (d, s)| (a + d, b + s));
        let left_bytes: u64 = live
            .iter()
            .filter_map(|i| i.size.map(|s| s.saturating_sub(i.downloaded)))
            .sum();
        let x = at.min.x + 14.0;
        // i18n: the phone's summary card: over the speed of every running download together
        let label = crate::i18n::t("Transfer rate");
        lead_text(
            ui,
            pos2(x, at.min.y + 20.0),
            label,
            font(13.0),
            colors().phone_muted,
        );
        // The speed, its figure large and its unit beside it.
        let rate = model::rate(speed);
        let (figure, unit) = rate.rsplit_once(' ').unwrap_or((rate.as_str(), ""));
        let big = font_bold(26.0);
        let fw = p
            .layout_no_wrap(figure.to_owned(), big.clone(), colors().phone_text)
            .size()
            .x;
        let y = at.min.y + 44.0;
        lead_text(ui, pos2(x, y), figure, big, colors().phone_text);
        lead_text(
            ui,
            pos2(x + fw + 5.0, y + 3.0),
            unit,
            font(15.0),
            colors().phone_muted,
        );
        // The button: Pause all, or the queue's Start / Stop.
        let (label, go, enabled, cmd) = match self.view {
            View::Queue(q) if queues => {
                let running = self.queues.get(q).is_some_and(|q| q.running);
                if running {
                    (
                        crate::i18n::tc("toolbar", "Stop Queue"),
                        false,
                        true,
                        Cmd::StopQueue(q),
                    )
                } else {
                    (
                        crate::i18n::tc("toolbar", "Start Queue"),
                        true,
                        self.queues.get(q).is_some_and(|q| !q.items.is_empty()),
                        Cmd::StartQueue(q),
                    )
                }
            }
            _ => (
                // i18n: the phone's summary card: a button that pauses every running download
                crate::i18n::t("Pause all"),
                false,
                self.can_stop_all(),
                Cmd::StopAll,
            ),
        };
        let bw = (p
            .layout_no_wrap(label.to_owned(), font(14.0), colors().phone_text)
            .size()
            .x
            + 28.0)
            .max(88.0);
        let button_at = egui::Rect::from_min_size(
            pos2(at.max.x - 14.0 - bw, at.min.y + 12.0),
            egui::vec2(bw, 40.0),
        );
        let pressed = phone_button(
            ui,
            button_at,
            egui::Id::unique(("phone-summary-button", label)),
            label,
            if go { Face::Go } else { Face::Standard },
            enabled,
            14.0,
        )
        .clicked();
        // The meter of the unfinished downloads together.
        let frac = if of > 0 {
            (got as f64 / of as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let shown =
            ui.ctx()
                .animate_value_with_time(egui::Id::unique("phone-summary-meter"), frac, 0.35);
        let bar =
            egui::Rect::from_min_size(pos2(x, at.min.y + 68.0), egui::vec2(at.width() - 28.0, 8.0));
        meter(&p, winui::rect(bar), shown, colors().phone_meter);
        // The line: how many run and are paused, how far, how long.
        let mut parts: Vec<String> = Vec::new();
        if !live.is_empty() {
            parts.push(crate::i18n::tn(
                live.len() as u64,
                "{n} downloading",
                "{n} downloading",
            ));
        }
        if paused > 0 {
            parts.push(crate::i18n::tn(
                paused as u64,
                // i18n: the phone's summary card: how many unfinished downloads aren't running
                "{n} paused",
                "{n} paused",
            ));
        }
        if of > 0 {
            parts.push(crate::i18n::fmt(
                // i18n: how much of a download (or of several) is in: "5.6 GB of 10.7 GB"
                crate::i18n::t("{done} of {size}"),
                &[
                    ("done", &crate::i18n::ltr(&model::size(got))),
                    ("size", &crate::i18n::ltr(&model::size(of))),
                ],
            ));
        }
        if speed > 0.0 && left_bytes > 0 {
            parts.push(crate::i18n::fmt(
                // i18n: the phone's summary card: the time the running downloads still need, "about 24 min left"
                crate::i18n::t("about {time} left"),
                &[("time", &model::time(left_bytes as f64 / speed))],
            ));
        }
        if parts.is_empty() {
            parts.push(crate::i18n::tn(
                self.items.len() as u64,
                "{n} download",
                "{n} downloads",
            ));
        }
        let line = elide(ui, &parts.join(" · "), font(13.0), at.width() - 28.0);
        lead_text(
            ui,
            pos2(x, at.min.y + 92.0),
            &line,
            font(13.0),
            colors().phone_muted,
        );
        let speech = format!("{label}: {rate}. {line}");
        let r = ui.interact(
            winui::rect(at),
            egui::Id::unique("phone-summary"),
            egui::Sense::hover(),
        );
        winui::expose(&r, egui::Role::Label, &speech, true, None);
        (pressed && enabled).then_some(cmd)
    }

    /// The views as chips in the strip at English `at`, scrolled sideways by a finger: All, each
    /// category that has downloads, Unfinished and Finished (the Queues page: its queues), each
    /// with its count, the shown one in the accent. A long press opens its menu (the desktop's
    /// Categories right-click). The view a tap asks for.
    fn chips(&mut self, ui: &mut Ui, at: egui::Rect, queues: bool) -> Option<View> {
        let ctx = ui.ctx().clone();
        let count = |v: View| self.items.iter().filter(|i| self.in_view(v, i)).count();
        let mut chips: Vec<(String, View)> = Vec::new();
        if queues {
            for (q, queue) in self.queues.iter().enumerate() {
                chips.push((
                    format!(
                        "{} ({})",
                        crate::i18n::t(&queue.name),
                        crate::i18n::integer(queue.items.len() as u64)
                    ),
                    View::Queue(q),
                ));
            }
        } else {
            let n = count(View::All);
            chips.push((
                format!(
                    "{} ({})",
                    crate::i18n::t("All"),
                    crate::i18n::integer(n as u64)
                ),
                View::All,
            ));
            for c in Category::named() {
                let n = count(View::Cat(c));
                if n > 0 || self.view == View::Cat(c) {
                    chips.push((
                        format!("{} ({})", c.shown(), crate::i18n::integer(n as u64)),
                        View::Cat(c),
                    ));
                }
            }
            for (label, v) in [
                ("Unfinished", View::Unfinished(None)),
                ("Finished", View::Finished(None)),
            ] {
                let n = count(v);
                chips.push((
                    format!(
                        "{} ({})",
                        crate::i18n::t(label),
                        crate::i18n::integer(n as u64)
                    ),
                    v,
                ));
            }
        }
        let p = ui.painter().clone();
        let widths: Vec<f32> = chips
            .iter()
            .map(|(label, _)| {
                p.layout_no_wrap(label.clone(), font_bold(14.0), colors().phone_text)
                    .size()
                    .x
                    + 24.0
            })
            .collect();
        let total: f32 = widths.iter().sum::<f32>() + 6.0 * (chips.len().max(1) - 1) as f32;
        let room = at.width() - 2.0 * EDGE;
        let max_off = (total - room).max(0.0);
        // Sideways: dragged by a finger (its own offset, mirrored as the strip is).
        let key = egui::Id::unique(("phone-chips-offset", queues));
        let strip = ui.interact(
            winui::rect(at),
            egui::Id::unique(("phone-chips", queues)),
            egui::Sense::drag(),
        );
        let mut off: f32 = ctx.data(|d| d.get_temp(key)).unwrap_or(0.0);
        if strip.dragged() {
            off -= strip.drag_delta().x * winui::fwd();
        }
        off = off.clamp(0.0, max_off);
        ctx.data_mut(|d| d.insert_temp(key, off));
        let clip = winui::rect(at).intersect(ui.clip_rect());
        let painter = p.with_clip_rect(clip);
        let mut x = at.min.x + EDGE - off;
        let mut picked = None;
        let mut menu = None;
        for ((label, view), w) in chips.iter().zip(&widths) {
            let chip = egui::Rect::from_min_size(pos2(x, at.min.y), egui::vec2(*w, at.height()));
            x += w + 6.0;
            let cs = winui::rect(chip);
            if !cs.intersects(clip) {
                continue;
            }
            let r = ui
                .interact(
                    cs.intersect(clip),
                    egui::Id::unique(("phone-chip", label.as_str())),
                    egui::Sense::click(),
                )
                .on_hover_text(label);
            let on = self.view == *view;
            let (fill, edge, ink) = if on {
                (
                    colors().phone_accent,
                    colors().phone_accent,
                    colors().phone_on_accent,
                )
            } else {
                (
                    colors().phone_chip,
                    colors().phone_button_border,
                    colors().phone_text,
                )
            };
            painter.rect_filled(cs, 4.0, fill);
            painter.rect_stroke(
                cs,
                4.0,
                egui::Stroke::new(1.0, edge),
                egui::StrokeKind::Inside,
            );
            if r.is_pointer_button_down_on() && !on {
                painter.rect_filled(cs, 4.0, colors().phone_grid.gamma_multiply(0.8));
            }
            painter.text(
                cs.center(),
                egui::Align2::CENTER_CENTER,
                label,
                if on { font_bold(14.0) } else { font(14.0) },
                ink,
            );
            winui::expose(&r, egui::Role::Button, label, true, Some(on));
            if held_long(ui, &r) || r.secondary_clicked() {
                menu = Some((*view, r.interact_pointer_pos().unwrap_or(cs.center())));
            } else if r.clicked() && !on {
                picked = Some(*view);
            }
        }
        if let Some((view, p)) = menu {
            self.open_popup_asked(Popup::Node(Some(view)), p, &ctx);
        }
        picked
    }

    /// The Settings page in `page`: the settings a phone changes most, by group, each row
    /// opening where it is set (Options' page, Torrent settings, the themes, the languages).
    fn settings_page(&self, ui: &mut Ui, page: egui::Rect) -> Option<Setting> {
        let top = egui::Rect::from_min_size(page.min, egui::vec2(page.width(), BAR_H));
        let below = egui::Rect::from_min_max(pos2(page.min.x, top.max.y), page.max);
        let mut picked = None;
        let general = self
            .settings
            .category_dir(Category::General, &self.downloads);
        let theme = crate::theme::current();
        let look = if self.settings.dark_mode_support && !self.settings.always_dark {
            crate::i18n::fmt(
                // i18n: the phone's Settings page, under Look: the theme's name, then that it is light or dark as the phone is
                crate::i18n::t("{theme} · follows the phone's light or dark"),
                &[("theme", crate::i18n::t(&theme.name))],
            )
        } else {
            crate::i18n::t(&theme.name).to_owned()
        };
        let language = crate::i18n::info(crate::i18n::code())
            .map(|i| crate::i18n::isolate(i.native))
            .unwrap_or_default();
        let version = crate::i18n::fmt(
            // i18n: the phone's Settings page, under About: the app's version, "Version 0.6.0"
            crate::i18n::t("Version {version}"),
            &[("version", &crate::i18n::ltr(crate::help::shown_version()))],
        );
        let groups: Vec<(&str, Vec<SettingRow>)> = vec![
            (
                crate::i18n::t("Downloads"),
                vec![
                    (
                        // i18n: the phone's Settings page: the folder downloads are saved to
                        crate::i18n::t("Save to"),
                        crate::i18n::ltr(&crate::dialogs::display_path(&general)),
                        Setting::Options(2),
                        Ico::Folder,
                    ),
                    (
                        // i18n: the phone's Settings page: how many connections a download opens
                        crate::i18n::t("Connections per download"),
                        crate::i18n::integer(u64::from(self.settings.max_connections)),
                        Setting::Options(4),
                        Ico::Link,
                    ),
                    (
                        crate::i18n::tc("toolbar", "Scheduler"),
                        String::new(),
                        Setting::Cmd(Cmd::Scheduler),
                        Ico::Clock,
                    ),
                    (
                        // i18n: the phone's Settings page: the speed limiter's settings
                        crate::i18n::t("Speed limiter"),
                        String::new(),
                        Setting::Cmd(Cmd::LimiterSettings),
                        Ico::Speed,
                    ),
                ],
            ),
            (
                // i18n: the phone's Settings page: the group of the torrents' settings
                crate::i18n::t("Torrents"),
                vec![(
                    // i18n: the phone's Settings page: opens the torrents' settings
                    crate::i18n::t("Torrent settings"),
                    String::new(),
                    Setting::Cmd(Cmd::TorrentSettings),
                    Ico::Magnet,
                )],
            ),
            (
                // i18n: the phone's Settings page: the group of how the app looks
                crate::i18n::t("View"),
                vec![
                    (
                        // i18n: the phone's Settings page: the theme
                        crate::i18n::t("Look"),
                        look,
                        Setting::Look,
                        Ico::Palette,
                    ),
                    (
                        crate::i18n::t("Language"),
                        language,
                        Setting::Cmd(Cmd::ChooseLanguage),
                        Ico::Language,
                    ),
                ],
            ),
            (
                crate::i18n::t("Help"),
                vec![
                    (
                        crate::i18n::t("About Mister Download Manager"),
                        version,
                        Setting::Cmd(Cmd::About),
                        Ico::Info,
                    ),
                    (
                        // i18n: About's link: the website's privacy policy (what MDM sends and keeps)
                        crate::i18n::t("Privacy policy"),
                        String::new(),
                        Setting::Privacy,
                        Ico::Shield,
                    ),
                    (
                        // i18n: the phone's Settings page: opens the whole Options window
                        crate::i18n::t("All options"),
                        String::new(),
                        Setting::Options(0),
                        Ico::Gear,
                    ),
                ],
            ),
        ];
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(below));
        body.set_clip_rect(below.intersect(ui.clip_rect()));
        body.painter()
            .rect_filled(below, 0.0, crate::phonekit::tones().surface);
        // Each group under its header, each setting a full-width row (phonekit): its icon, its
        // name and its value under it, opening where it is set.
        egui::ScrollArea::vertical()
            .id_salt("phone-settings")
            .auto_shrink([false, false])
            .show(&mut body, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (title, rows) in &groups {
                    crate::phonekit::section_header(ui, title);
                    for (label, value, act, ico) in rows {
                        let row = crate::phonekit::Row::new(label)
                            .summary(value)
                            .icon(*ico)
                            .trailing(crate::phonekit::Trailing::Chevron);
                        let id = egui::Id::unique(("phone-setting", *label));
                        if crate::phonekit::row(ui, id, &row).clicked() {
                            picked = Some(*act);
                        }
                    }
                }
                ui.add_space(16.0);
            });
        // Its top bar over the scrolled rows.
        top_bar(ui, top);
        logo(
            ui,
            egui::Rect::from_center_size(
                pos2(top.min.x + PAD + 15.0, top.center().y),
                egui::vec2(30.0, 30.0),
            ),
        );
        bar_title(
            ui,
            top,
            top.min.x + PAD + 40.0,
            Tab::Settings.label(),
            page.width() - PAD * 2.0 - 40.0,
        );
        picked
    }

    /// Whether a menu sheet, selection mode, the search or another page than Downloads is
    /// over the list (Back closes it, or goes to Downloads).
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) fn phone_overlay(&self, ctx: &egui::Context) -> bool {
        self.popup.is_some()
            || !self.phone_pages.is_empty()
            || current_tab(ctx) != Tab::Downloads
            || ctx
                .data(|d| d.get_temp::<bool>(picking_id()))
                .unwrap_or(false)
            || ctx
                .data(|d| d.get_temp::<bool>(search_id()))
                .unwrap_or(false)
    }
}

/// The summary card's height ([`App::summary_card`]).
const SUMMARY_H: f32 = 112.0;

/// The Browser page in `page` while the phone's browser is being made: its top bar, and a word
/// of what comes, and what works meanwhile (Share).
fn browser_page(ui: &mut Ui, page: egui::Rect) {
    let top = egui::Rect::from_min_size(page.min, egui::vec2(page.width(), BAR_H));
    top_bar(ui, top);
    logo(
        ui,
        egui::Rect::from_center_size(
            pos2(top.min.x + PAD + 15.0, top.center().y),
            egui::vec2(30.0, 30.0),
        ),
    );
    bar_title(
        ui,
        top,
        top.min.x + PAD + 40.0,
        Tab::Browser.label(),
        page.width() - PAD * 2.0 - 40.0,
    );
    let c = pos2(page.center().x, top.max.y + (page.max.y - top.max.y) * 0.4);
    let p = ui.painter();
    icon(
        p,
        c + egui::vec2(0.0, -44.0),
        56.0,
        Ico::Globe,
        colors().phone_muted,
        2.0,
    );
    // i18n: the phone's Browser page, until the app's own browser comes
    let title = crate::i18n::t("The browser is coming soon");
    let width = page.width() - 2.0 * 32.0;
    let galley = |text: &str, f: egui::FontId, color| {
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), f, color, width);
        job.halign = egui::Align::Center;
        p.layout_job(job)
    };
    let g = galley(title, font_bold(18.0), colors().phone_text);
    let gh = g.size().y;
    p.galley(pos2(c.x, c.y), g, colors().phone_text);
    let sub = galley(
        // i18n: the phone's Browser page, under "The browser is coming soon"
        crate::i18n::t(
            "Until then, share a link from any browser to Mister Download Manager, or copy it and tap Add link.",
        ),
        font(14.0),
        colors().phone_muted,
    );
    p.galley(pos2(c.x, c.y + gh + 10.0), sub, colors().phone_muted);
}

/// The bottom bar in `at`, `tab` chosen: each page's icon over its name, the chosen one in the
/// accent with a short line under it. The page a tap asks for.
fn nav_bar(ui: &mut Ui, at: egui::Rect, tab: Tab) -> Option<Tab> {
    let dests: Vec<crate::phonekit::Dest> = Tab::ALL
        .iter()
        .map(|t| crate::phonekit::Dest {
            icon: t.icon(),
            label: t.label(),
        })
        .collect();
    let chosen = Tab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
    crate::phonekit::nav_bar(ui, at, egui::Id::unique("phone-nav"), &dests, chosen)
        .map(|k| Tab::ALL[k])
}

/// The bottom bar's background in `at` (English): the surface and its top line.
fn bar_back(ui: &Ui, at: egui::Rect) {
    // The navigation bar's tone (phonekit::nav_bar's).
    ui.painter()
        .rect_filled(winui::rect(at), 0.0, crate::phonekit::tones().container);
}

/// A page's top bar in `at` (English): Material's small top app bar's surface (no line: the
/// page's own colour runs on behind the status bar above it).
fn top_bar(ui: &Ui, at: egui::Rect) {
    ui.painter()
        .rect_filled(winui::rect(at), 0.0, crate::phonekit::tones().surface);
}

/// A top-level page's title in its top bar, from English x `x`: Title Large, cut to `width`.
fn bar_title(ui: &Ui, top: egui::Rect, x: f32, title: &str, width: f32) {
    let s = winui::rect(egui::Rect::from_min_size(
        pos2(x, top.min.y),
        egui::vec2(width, 0.0),
    ));
    let start = if winui::rtl() { s.max.x } else { s.min.x };
    let g = crate::phonekit::layout(
        ui,
        title,
        crate::phonekit::Type::TitleLarge.font_capped(1.5),
        crate::phonekit::tones().on_surface,
        width,
        1,
    );
    let gh = g.size().y;
    crate::phonekit::draw_from_start(ui, g, start, top.center().y - gh / 2.0);
}

/// MDM's icon at English `at` (mirrored in a right-to-left interface).
fn logo(ui: &Ui, at: egui::Rect) {
    let screen = winui::rect(at);
    egui::Image::from_bytes(
        "bytes://mdm-48.png",
        include_bytes!("../assets/icons/app/mdm-48.png"),
    )
    .paint_at(ui, screen);
}

/// A card at `screen`: the surface, 8 pt corners, its edge.
pub(crate) fn card(p: &egui::Painter, screen: egui::Rect) {
    p.rect_filled(screen, 8.0, colors().phone_surface);
    p.rect_stroke(
        screen,
        8.0,
        egui::Stroke::new(1.0, colors().phone_line),
        egui::StrokeKind::Inside,
    );
}

/// A progress bar at `screen`, `frac` (0 to 1) of it in `fill`: the track, its edge, 2 pt
/// corners (the desktop's meter, in the phone's colours).
pub(crate) fn meter(p: &egui::Painter, screen: egui::Rect, frac: f32, fill: egui::Color32) {
    p.rect_filled(screen, 2.0, colors().phone_track);
    let frac = frac.clamp(0.0, 1.0);
    if frac > 0.0 {
        let w = screen.width() * frac;
        let done = if winui::rtl() {
            egui::Rect::from_min_max(pos2(screen.max.x - w, screen.min.y), screen.max)
        } else {
            egui::Rect::from_min_size(screen.min, egui::vec2(w, screen.height()))
        };
        p.rect_filled(done, 2.0, fill);
    }
    p.rect_stroke(
        screen,
        2.0,
        egui::Stroke::new(1.0, colors().phone_track_edge),
        egui::StrokeKind::Inside,
    );
}

/// A button's look ([`phone_button`]).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Face {
    /// Windows 11's button: its light face, its border and darker bottom edge.
    Standard,
    /// MDM's green with its darker bottom edge: the page's go action.
    Go,
}

/// A button at English `at`, `label` centred in `size` pt: its face ([`Face`]), pressed darker,
/// greyed when not `enabled`.
pub(crate) fn phone_button(
    ui: &mut Ui,
    at: egui::Rect,
    id: egui::Id,
    label: &str,
    face: Face,
    enabled: bool,
    size: f32,
) -> egui::Response {
    let screen = winui::rect(at);
    let r = ui.interact(
        screen,
        id,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let p = ui.painter();
    let down = enabled && r.is_pointer_button_down_on();
    let radius = if at.height() >= 48.0 { 6.0 } else { 5.0 };
    let c = colors();
    let (edge, border, fill, ink, text) = match face {
        Face::Go => (
            c.go_edge,
            c.go,
            if down {
                crate::derive::mix(c.go, c.go_edge, 0.35)
            } else {
                c.go
            },
            c.go_ink,
            font_bold(size),
        ),
        Face::Standard => (
            c.phone_button_bottom,
            c.phone_button_border,
            if down {
                crate::derive::mix(c.phone_button, c.phone_button_border, 0.45)
            } else {
                c.phone_button
            },
            c.phone_text,
            font(size),
        ),
    };
    let fade = |col: egui::Color32| {
        if enabled {
            col
        } else {
            col.gamma_multiply(0.45)
        }
    };
    // The bottom edge (2 pt on a go action), the border round it, then the face.
    let bottom = if face == Face::Go { 2.0 } else { 1.0 };
    p.rect_filled(screen, radius, fade(edge));
    p.rect_filled(
        egui::Rect::from_min_max(screen.min, pos2(screen.max.x, screen.max.y - bottom)),
        radius,
        fade(border),
    );
    let inner = if face == Face::Go {
        egui::Rect::from_min_max(screen.min, pos2(screen.max.x, screen.max.y - bottom))
    } else {
        egui::Rect::from_min_max(
            screen.min + egui::vec2(1.0, 1.0),
            pos2(screen.max.x - 1.0, screen.max.y - bottom),
        )
    };
    p.rect_filled(inner, radius - 1.0, fade(fill));
    let shown = elide(ui, label, text.clone(), at.width() - 12.0);
    ui.painter().text(
        screen.center() - egui::vec2(0.0, bottom / 2.0),
        egui::Align2::CENTER_CENTER,
        shown,
        text,
        if enabled {
            ink
        } else {
            ink.gamma_multiply(0.5)
        },
    );
    winui::expose(&r, egui::Role::Button, label, enabled, None);
    r
}

/// The green Add link at English `at`, with its shadow: + and its label.
fn add_link_button(ui: &mut Ui, at: egui::Rect, label: &str) -> bool {
    let screen = winui::rect(at);
    let shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: egui::Color32::from_black_alpha(56),
    };
    ui.painter().add(shadow.as_shape(screen, 8.0));
    let r = phone_button(
        ui,
        at,
        egui::Id::unique("phone-add-link"),
        "",
        Face::Go,
        true,
        16.0,
    );
    let p = ui.painter();
    let plus = winui::rect(egui::Rect::from_center_size(
        pos2(at.min.x + 14.0 + 11.0, at.center().y - 1.0),
        egui::Vec2::ZERO,
    ))
    .center();
    icon(p, plus, 22.0, Ico::Plus, colors().go_ink, 2.6);
    lead_text(
        ui,
        pos2(at.min.x + 14.0 + 22.0 + 8.0, at.center().y - 1.0),
        label,
        font_bold(16.0),
        colors().go_ink,
    );
    winui::expose(&r, egui::Role::Button, label, true, None);
    r.clicked()
}

/// The phone's drawn icons, after the design's 24-unit outlines.
#[derive(Clone, Copy)]
pub(crate) enum Ico {
    Search,
    More,
    Pause,
    Play,
    Folder,
    Download,
    Globe,
    Queues,
    Sliders,
    Plus,
    Close,
    Back,
    Chevron,
    SelectAll,
    Copy,
    File,
    Pencil,
    Check,
    Link,
    Clock,
    Speed,
    Magnet,
    Palette,
    Language,
    Info,
    Shield,
    Gear,
}

/// `ico` centred on `c` (screen), `size` pt square, in `color`, its lines `width` (in the
/// design's 24 units). Pointing ones (Back, the chevron) point the reading's way.
pub(crate) fn icon(
    p: &egui::Painter,
    c: Pos2,
    size: f32,
    ico: Ico,
    color: egui::Color32,
    width: f32,
) {
    let s = size / 24.0;
    let dir = if winui::rtl() { -1.0 } else { 1.0 };
    let mirrored = matches!(ico, Ico::Back | Ico::Chevron);
    let at = |x: f32, y: f32| {
        let dx = (x - 12.0) * s;
        c + egui::vec2(if mirrored { dx * dir } else { dx }, (y - 12.0) * s)
    };
    let stroke = egui::Stroke::new(width * s, color);
    let line = |pts: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            pts.iter().map(|(x, y)| at(*x, *y)).collect(),
            stroke,
        ));
    };
    let closed = |pts: &[(f32, f32)]| {
        p.add(egui::Shape::closed_line(
            pts.iter().map(|(x, y)| at(*x, *y)).collect(),
            stroke,
        ));
    };
    match ico {
        Ico::Search => {
            p.circle_stroke(at(11.0, 11.0), 7.0 * s, stroke);
            line(&[(16.0, 16.0), (20.0, 20.0)]);
        }
        Ico::More => {
            for y in [5.0, 12.0, 19.0] {
                p.circle_filled(at(12.0, y), 1.8 * s, color);
            }
        }
        Ico::Pause => {
            for x in [6.0, 14.0] {
                p.rect_filled(
                    egui::Rect::from_min_max(at(x, 5.0), at(x + 4.0, 19.0)),
                    1.0 * s,
                    color,
                );
            }
        }
        Ico::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![at(8.0, 5.0), at(19.5, 12.0), at(8.0, 19.0)],
                color,
                egui::Stroke::NONE,
            ));
        }
        Ico::Folder => closed(&[
            (3.0, 7.0),
            (5.0, 5.0),
            (9.0, 5.0),
            (11.0, 7.0),
            (19.0, 7.0),
            (21.0, 9.0),
            (21.0, 17.0),
            (19.0, 19.0),
            (5.0, 19.0),
            (3.0, 17.0),
        ]),
        Ico::Download => {
            line(&[(12.0, 4.0), (12.0, 15.0)]);
            line(&[(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)]);
            line(&[(5.0, 20.0), (19.0, 20.0)]);
        }
        Ico::Globe => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * s, stroke);
            line(&[(3.0, 12.0), (21.0, 12.0)]);
            for side in [1.0, -1.0] {
                let pts: Vec<(f32, f32)> = (0..=16)
                    .map(|k| {
                        let a = std::f32::consts::PI * k as f32 / 16.0;
                        (12.0 + side * 2.6 * a.sin(), 12.0 - 9.0 * a.cos())
                    })
                    .collect();
                line(&pts);
            }
        }
        Ico::Queues => {
            line(&[(4.0, 6.0), (20.0, 6.0)]);
            line(&[(4.0, 12.0), (20.0, 12.0)]);
            line(&[(4.0, 18.0), (14.0, 18.0)]);
        }
        Ico::Sliders => {
            line(&[(4.0, 7.0), (14.0, 7.0)]);
            line(&[(18.0, 7.0), (20.0, 7.0)]);
            p.circle_stroke(at(16.0, 7.0), 2.0 * s, stroke);
            line(&[(4.0, 17.0), (8.0, 17.0)]);
            line(&[(12.0, 17.0), (20.0, 17.0)]);
            p.circle_stroke(at(10.0, 17.0), 2.0 * s, stroke);
        }
        Ico::Plus => {
            line(&[(12.0, 5.0), (12.0, 19.0)]);
            line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        Ico::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Ico::Back => {
            line(&[(19.0, 12.0), (5.0, 12.0)]);
            line(&[(11.0, 6.0), (5.0, 12.0), (11.0, 18.0)]);
        }
        Ico::Chevron => line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]),
        Ico::SelectAll => {
            closed(&[(4.0, 4.0), (20.0, 4.0), (20.0, 20.0), (4.0, 20.0)]);
            line(&[(8.0, 12.0), (11.0, 15.5), (16.5, 8.5)]);
        }
        Ico::Copy => {
            closed(&[(9.0, 9.0), (20.0, 9.0), (20.0, 20.0), (9.0, 20.0)]);
            line(&[(5.0, 15.0), (5.0, 5.0), (6.0, 4.0), (16.0, 4.0)]);
        }
        Ico::Pencil => {
            closed(&[
                (4.0, 20.0),
                (8.0, 20.0),
                (19.0, 9.0),
                (15.0, 5.0),
                (4.0, 16.0),
            ]);
            line(&[(13.5, 6.5), (17.5, 10.5)]);
        }
        Ico::File => {
            closed(&[
                (6.0, 3.0),
                (14.0, 3.0),
                (19.0, 8.0),
                (19.0, 21.0),
                (6.0, 21.0),
            ]);
            line(&[(14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
        }
        Ico::Check => line(&[(5.0, 12.5), (10.0, 17.5), (19.5, 7.0)]),
        Ico::Link => {
            // Two links of a chain, slanted.
            line(&[(10.0, 14.0), (14.0, 10.0)]);
            line(&[
                (11.0, 7.0),
                (13.0, 5.0),
                (16.0, 4.0),
                (19.0, 5.0),
                (20.0, 8.0),
                (19.0, 11.0),
                (17.0, 13.0),
            ]);
            line(&[
                (13.0, 17.0),
                (11.0, 19.0),
                (8.0, 20.0),
                (5.0, 19.0),
                (4.0, 16.0),
                (5.0, 13.0),
                (7.0, 11.0),
            ]);
        }
        Ico::Clock => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * s, stroke);
            line(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)]);
        }
        Ico::Speed => {
            // A gauge: its arc and its needle.
            let pts: Vec<(f32, f32)> = (0..=16)
                .map(|k| {
                    let a = std::f32::consts::PI * (1.0 + k as f32 / 16.0);
                    (12.0 + 9.0 * a.cos(), 15.0 + 9.0 * a.sin())
                })
                .collect();
            line(&pts);
            line(&[(12.0, 15.0), (16.5, 9.5)]);
            p.circle_filled(at(12.0, 15.0), 1.6 * s, color);
        }
        Ico::Magnet => {
            line(&[
                (6.0, 4.0),
                (6.0, 12.0),
                (7.0, 16.0),
                (9.5, 18.5),
                (12.0, 19.0),
                (14.5, 18.5),
                (17.0, 16.0),
                (18.0, 12.0),
                (18.0, 4.0),
            ]);
            line(&[
                (10.0, 4.0),
                (10.0, 12.0),
                (12.0, 14.5),
                (14.0, 12.0),
                (14.0, 4.0),
            ]);
            line(&[(6.0, 8.0), (10.0, 8.0)]);
            line(&[(14.0, 8.0), (18.0, 8.0)]);
        }
        Ico::Palette => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * s, stroke);
            for (x, y) in [(8.0, 10.0), (12.0, 7.5), (16.0, 10.0)] {
                p.circle_filled(at(x, y), 1.4 * s, color);
            }
            p.circle_stroke(at(13.5, 15.5), 2.0 * s, stroke);
        }
        Ico::Language => {
            // A letter A beside a character's strokes, the usual sign for languages.
            line(&[(3.0, 6.0), (13.0, 6.0)]);
            line(&[(8.0, 4.0), (8.0, 6.0)]);
            line(&[(11.0, 6.0), (9.5, 10.5), (6.5, 13.5), (4.0, 15.0)]);
            line(&[(6.5, 9.0), (9.0, 12.5), (11.5, 14.0)]);
            line(&[(11.0, 21.0), (15.5, 11.0), (20.0, 21.0)]);
            line(&[(12.8, 17.5), (18.2, 17.5)]);
        }
        Ico::Info => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * s, stroke);
            line(&[(12.0, 11.0), (12.0, 17.0)]);
            p.circle_filled(at(12.0, 7.8), 1.3 * s, color);
        }
        Ico::Shield => closed(&[
            (12.0, 3.0),
            (19.0, 6.0),
            (19.0, 11.0),
            (17.5, 16.0),
            (12.0, 21.0),
            (6.5, 16.0),
            (5.0, 11.0),
            (5.0, 6.0),
        ]),
        Ico::Gear => {
            p.circle_stroke(at(12.0, 12.0), 3.0 * s, stroke);
            let pts: Vec<(f32, f32)> = (0..=48)
                .map(|k| {
                    let a = std::f32::consts::TAU * k as f32 / 48.0;
                    // Eight teeth: the radius steps between 6.5 and 9.
                    let tooth = ((a * 8.0 / std::f32::consts::TAU + 0.25).fract() < 0.5) as u8;
                    let r = if tooth == 1 { 9.0 } else { 6.8 };
                    (12.0 + r * a.cos(), 12.0 + r * a.sin())
                })
                .collect();
            line(&pts);
        }
    }
}

/// What a touch on the list asked for.
#[derive(Default)]
struct ListTouch {
    /// A row tapped: its index, and whether it was held (a long press).
    tapped: Option<(usize, bool)>,
    /// A row's menu asked for (a right-click in the desktop's preview), where.
    menu: Option<(usize, Pos2)>,
    /// A row's own button tapped, for a row in this state: Pause, Resume, or its folder.
    action: Option<(usize, RowState)>,
}

/// What a row's own button does ([`phone_list`]).
#[derive(Clone, Copy, PartialEq)]
enum RowState {
    /// Downloading: Pause.
    Running,
    /// Stopped, failed or waiting: Resume.
    Stopped,
    /// Complete (or can't start): its folder.
    Done,
}

/// One row of the phone's list, worked out from its download and its desktop row.
struct PhoneRow {
    name: String,
    /// Its type on its tile: the extension, "TOR" for a torrent.
    tile: String,
    tile_ink: egui::Color32,
    /// Web or Torrent, and the chip's colour.
    source: String,
    source_fill: egui::Color32,
    /// How far it is while it isn't complete (the size known).
    progress: Option<f32>,
    /// Its line: what it is doing and its figures.
    meta: String,
    state: RowState,
}

impl PhoneRow {
    fn of(it: &Item, row: &list::Row) -> Self {
        let torrent = it.torrent.is_some() || it.remote.is_some();
        let state = if it.live.is_some() {
            RowState::Running
        } else if it.can_start() {
            RowState::Stopped
        } else {
            RowState::Done
        };
        let c = colors();
        let tile_ink = if torrent {
            c.phone_kind_torrent
        } else {
            kind_ink(&it.file_name)
        };
        let tile = if torrent {
            "TOR".to_owned()
        } else {
            std::path::Path::new(&it.file_name)
                .extension()
                .map(|e| e.to_string_lossy().to_uppercase())
                .filter(|e| !e.is_empty() && e.chars().count() <= 4)
                .unwrap_or_default()
        };
        let size = it.size.map(model::size);
        let done = model::size(it.size.map_or(it.downloaded, |s| it.downloaded.min(s)));
        let of_size = |size: &str| {
            crate::i18n::fmt(
                crate::i18n::t("{done} of {size}"),
                &[
                    ("done", &crate::i18n::ltr(&done)),
                    ("size", &crate::i18n::ltr(size)),
                ],
            )
        };
        let mut parts: Vec<String> = Vec::new();
        match state {
            RowState::Running => {
                parts.push(
                    size.as_deref()
                        .map_or_else(|| crate::i18n::ltr(&done), of_size),
                );
                if !row.cells[list::RATE].is_empty() {
                    parts.push(crate::i18n::ltr(&row.cells[list::RATE]));
                }
                if !row.cells[4].is_empty() {
                    parts.push(row.cells[4].clone());
                }
            }
            RowState::Stopped => {
                parts.push(crate::i18n::t(row.status_group).to_owned());
                if let Some(f) = it.list_fraction() {
                    parts.push(crate::i18n::percent(f, 0));
                }
                parts.push(
                    size.as_deref()
                        .map_or_else(|| crate::i18n::ltr(&done), of_size),
                );
            }
            RowState::Done => {
                parts.push(row.cells[list::STATUS].clone());
                if let Some(s) = &size {
                    parts.push(crate::i18n::ltr(s));
                }
                if !row.cells[6].is_empty() {
                    parts.push(row.cells[6].clone());
                }
            }
        }
        PhoneRow {
            name: crate::i18n::isolate(&it.file_name),
            tile,
            tile_ink,
            source: crate::i18n::t(if torrent { "Torrent" } else { "Web" }).to_owned(),
            source_fill: if torrent { c.chip_torrent } else { c.chip_web },
            progress: (state != RowState::Done)
                .then(|| row.progress.map(|f| f.clamp(0.0, 1.0) as f32))
                .flatten(),
            meta: parts
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
            state,
        }
    }

    /// A row whose download is gone from the list this frame: its desktop row's words.
    fn bare(row: &list::Row) -> Self {
        PhoneRow {
            name: row.cells[0].clone(),
            tile: String::new(),
            tile_ink: colors().phone_muted,
            source: crate::i18n::t(&row.cells[list::SOURCE]).to_owned(),
            source_fill: colors().chip_web,
            progress: None,
            meta: row.cells[list::STATUS].clone(),
            state: RowState::Done,
        }
    }
}

/// Whether the top bar is a search box (kept with the window's memory).
fn search_id() -> egui::Id {
    egui::Id::unique("phone-search")
}

/// The list's File Name filter (the desktop's, `list::Filter::Text`): `query`, or none when
/// empty.
fn set_name_filter(list: &mut list::ListState, query: &str) {
    if list.filters.is_empty() {
        list.filters.resize(list::COLS, None);
    }
    list.filters[0] = (!query.is_empty()).then(|| list::Filter::Text(query.to_owned()));
}

/// Whether the list is in selection mode (kept with the window's memory).
fn picking_id() -> egui::Id {
    egui::Id::unique("phone-picking")
}

/// The download list in `ui`'s room (the list's card), one row per download: its type's tile,
/// its name and its source's chip, then (not done) its progress bar, and its line ([`PhoneRow`]);
/// at its end its own button (Pause, Resume, or its folder; [`RowState`]). In selection mode
/// (`picking`) a check circle takes the tile's place and the picked rows are tinted. Room is
/// left under the last row for Add link.
fn phone_list(ui: &mut Ui, rows: &[PhoneRow], selected: &[bool], picking: bool) -> ListTouch {
    let mut touch = ListTouch::default();
    let width = ui.max_rect().width();
    let left = ui.max_rect().min.x;
    // Its own surface: the card's width, mirrored in a right-to-left interface.
    let _surface = winui::Surface::enter(left, left + width);
    egui::ScrollArea::vertical()
        .id_salt("phone-list")
        .auto_shrink([false, false])
        .show_rows(ui, ROW_H, rows.len(), |ui, range| {
            let end = range.end;
            for i in range {
                let row = &rows[i];
                let (screen, r) =
                    ui.allocate_exact_size(egui::vec2(width, ROW_H), egui::Sense::click());
                // English, mirrored where drawn.
                let at = winui::rect(screen);
                let picked = picking && selected.get(i).copied().unwrap_or(false);
                if picked {
                    ui.painter().rect_filled(
                        screen,
                        0.0,
                        colors().phone_accent.gamma_multiply(0.14),
                    );
                }
                ripple(ui, screen, &r);
                let mid = at.center().y;
                if picking {
                    check_circle(
                        ui,
                        r.id,
                        winui::rect(egui::Rect::from_center_size(
                            pos2(at.min.x + 12.0 + 22.0, mid),
                            egui::vec2(24.0, 24.0),
                        )),
                        picked,
                    );
                } else {
                    tile(
                        ui,
                        winui::rect(egui::Rect::from_min_size(
                            pos2(at.min.x + 12.0, mid - 22.0),
                            egui::vec2(44.0, 44.0),
                        )),
                        &row.tile,
                        row.tile_ink,
                    );
                }
                // Its own button at its end (not in selection mode).
                let button = (!picking).then(|| {
                    egui::Rect::from_min_size(
                        pos2(at.max.x - 4.0 - TOUCH, mid - TOUCH / 2.0),
                        egui::vec2(TOUCH, TOUCH),
                    )
                });
                let text_x = at.min.x + 12.0 + 44.0 + 12.0;
                let text_end = at.max.x
                    - if button.is_some() {
                        4.0 + TOUCH + 2.0
                    } else {
                        12.0
                    };
                let text_w = text_end - text_x;
                let active = row.progress.is_some() || row.state != RowState::Done;
                let (name_y, meta_y) = if active { (21.5, 59.0) } else { (28.0, 52.5) };
                // The name, then the source's chip after it.
                let chip_font = font_bold(11.0);
                let chip_w = ui
                    .painter()
                    .layout_no_wrap(row.source.clone(), chip_font.clone(), colors().chip_text)
                    .size()
                    .x
                    + 12.0;
                let name = elide(ui, &row.name, font_bold(16.0), text_w - chip_w - 6.0);
                let name_w = ui
                    .painter()
                    .layout_no_wrap(name.clone(), font_bold(16.0), colors().phone_text)
                    .size()
                    .x;
                lead_text(
                    ui,
                    pos2(text_x, at.min.y + name_y),
                    &name,
                    font_bold(16.0),
                    colors().phone_text,
                );
                let chip = winui::rect(egui::Rect::from_min_size(
                    pos2(text_x + name_w + 6.0, at.min.y + name_y - 9.0),
                    egui::vec2(chip_w, 18.0),
                ));
                ui.painter().rect_filled(chip, 3.0, row.source_fill);
                ui.painter().text(
                    chip.center(),
                    egui::Align2::CENTER_CENTER,
                    &row.source,
                    chip_font,
                    colors().chip_text,
                );
                // The progress bar, moving smoothly to where it is; grey while paused.
                if active {
                    let frac = row.progress.unwrap_or(0.0);
                    let shown = ui
                        .ctx()
                        .animate_value_with_time(r.id.with("bar"), frac, 0.35);
                    let bar = egui::Rect::from_min_size(
                        pos2(text_x, at.min.y + 37.5),
                        egui::vec2(text_w, 8.0),
                    );
                    let fill = if row.state == RowState::Running {
                        colors().phone_meter
                    } else {
                        colors().phone_paused
                    };
                    meter(ui.painter(), winui::rect(bar), shown, fill);
                }
                let meta = elide(ui, &row.meta, font(13.0), text_w);
                lead_text(
                    ui,
                    pos2(text_x, at.min.y + meta_y),
                    &meta,
                    font(13.0),
                    colors().phone_muted,
                );
                ui.painter().hline(
                    screen.x_range(),
                    screen.max.y - 0.5,
                    egui::Stroke::new(1.0, colors().phone_grid),
                );
                // Its own button, over the row (a tap on it isn't one on the row).
                let mut on_button = false;
                if let Some(b) = button {
                    let bs = winui::rect(b);
                    let br = ui.interact(bs, r.id.with("own"), egui::Sense::click());
                    on_button |= br.hovered() || br.is_pointer_button_down_on();
                    row_button(ui, bs, row.state, &row.name, &br);
                    if br.clicked() {
                        touch.action = Some((i, row.state));
                    }
                }
                let speech = format!("{}, {}, {}", row.name, row.source, row.meta);
                winui::expose(&r, egui::Role::ListItem, &speech, true, Some(picked));
                let held = !on_button && held_long(ui, &r);
                // The release that ends a long press is no tap: it picked the row already.
                let after_hold = r.clicked()
                    && ui.data_mut(|d| d.remove_temp::<bool>(r.id.with("held-done")).is_some());
                if r.secondary_clicked() {
                    let p = r.interact_pointer_pos().unwrap_or(screen.center());
                    touch.menu = Some((i, p));
                } else if held {
                    touch.tapped = Some((i, true));
                    ui.data_mut(|d| d.insert_temp(r.id.with("held-done"), true));
                } else if r.clicked() && !after_hold && !on_button {
                    touch.tapped = Some((i, false));
                }
            }
            // Room under the last row for Add link, which floats over the list's end.
            if end == rows.len() && !picking {
                ui.add_space(84.0);
            }
        });
    touch
}

/// The colour a file's type is written in on its tile, by its kind (its category).
pub(crate) fn kind_ink(name: &str) -> egui::Color32 {
    let c = colors();
    match Category::of(name) {
        Category::Video => c.phone_kind_video,
        Category::Programs => c.phone_kind_program,
        Category::Compressed => c.phone_kind_compressed,
        Category::Music => c.phone_kind_music,
        Category::Documents => c.phone_kind_document,
        Category::Torrents => c.phone_kind_torrent,
        _ => c.phone_muted,
    }
}

/// A folder's icon centred on `c` (screen), `size` pt: filled, with its edge.
pub(crate) fn folder_icon(p: &egui::Painter, c: Pos2, size: f32) {
    let s = size / 24.0;
    let at = |pts: &[(f32, f32)]| -> Vec<Pos2> {
        pts.iter()
            .map(|(x, y)| c + egui::vec2((x - 12.0) * s, (y - 12.0) * s))
            .collect()
    };
    // Filled in two convex parts (its tab, its body), then edged all round.
    let tab = [(3.0, 7.0), (5.0, 5.0), (9.0, 5.0), (11.0, 7.0)];
    let body = [
        (3.0, 7.0),
        (19.0, 7.0),
        (21.0, 9.0),
        (21.0, 17.0),
        (19.0, 19.0),
        (5.0, 19.0),
        (3.0, 17.0),
    ];
    for part in [&tab[..], &body[..]] {
        p.add(egui::Shape::convex_polygon(
            at(part),
            colors().phone_folder,
            egui::Stroke::NONE,
        ));
    }
    p.add(egui::Shape::closed_line(
        at(&[
            (3.0, 7.0),
            (5.0, 5.0),
            (9.0, 5.0),
            (11.0, 7.0),
            (19.0, 7.0),
            (21.0, 9.0),
            (21.0, 17.0),
            (19.0, 19.0),
            (5.0, 19.0),
            (3.0, 17.0),
        ]),
        egui::Stroke::new(1.0, colors().phone_folder_edge),
    ));
}

/// A file type's tile at `screen`: its extension in its kind's colour (a page when it has none).
pub(crate) fn tile(ui: &Ui, screen: egui::Rect, text: &str, ink: egui::Color32) {
    let p = ui.painter();
    p.rect_filled(screen, 6.0, colors().phone_tile);
    p.rect_stroke(
        screen,
        6.0,
        egui::Stroke::new(1.0, colors().phone_line),
        egui::StrokeKind::Inside,
    );
    if text.is_empty() {
        icon(p, screen.center(), 22.0, Ico::File, ink, 1.8);
    } else {
        p.text(
            screen.center(),
            egui::Align2::CENTER_CENTER,
            text,
            font_bold(11.0),
            ink,
        );
    }
}

/// A row's own button at `screen`: Pause while it runs, Resume when it can go on (both in the
/// accent), its folder when it is done.
fn row_button(ui: &Ui, screen: egui::Rect, state: RowState, name: &str, r: &egui::Response) {
    let c = screen.center();
    if r.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(screen.shrink(2.0), 6.0, colors().phone_grid);
    }
    let (ico, ink, label) = match state {
        RowState::Running => (
            Ico::Pause,
            colors().phone_accent_text,
            // i18n: a download's own button in the phone's list; {name} its file's name
            crate::i18n::t("Pause {name}"),
        ),
        RowState::Stopped => (
            Ico::Play,
            colors().phone_accent_text,
            // i18n: a download's own button in the phone's list; {name} its file's name
            crate::i18n::t("Resume {name}"),
        ),
        RowState::Done => (
            Ico::Folder,
            colors().phone_muted,
            // i18n: a finished download's own button in the phone's list; {name} its file's name
            crate::i18n::t("Open the folder of {name}"),
        ),
    };
    icon(ui.painter(), c, 22.0, ico, ink, 1.8);
    winui::expose(
        r,
        egui::Role::Button,
        &crate::i18n::fmt(label, &[("name", name)]),
        true,
        None,
    );
}

/// Where a finger pressed `r` (at `screen`): a circle spreading from it while it is down, fading
/// once let go, as Android's lists answer a touch.
fn ripple(ui: &Ui, screen: egui::Rect, r: &egui::Response) {
    let key = r.id.with("ripple");
    let now = ui.input(|i| i.time);
    let down = r.is_pointer_button_down_on();
    let mut state = ui.data(|d| d.get_temp::<(Pos2, f64, Option<f64>)>(key));
    if down {
        if state.is_none_or(|(_, _, up)| up.is_some()) {
            let at = ui
                .input(|i| i.pointer.press_origin())
                .unwrap_or(screen.center());
            state = Some((at, now, None));
        }
    } else if let Some((at, start, None)) = state {
        state = Some((at, start, Some(now)));
    }
    let Some((at, start, up)) = state else {
        return;
    };
    let grow = ((now - start) / 0.35).min(1.0) as f32;
    let fade = up.map_or(1.0, |u| 1.0 - ((now - u) / 0.25).min(1.0) as f32);
    if fade <= 0.0 {
        ui.data_mut(|d| d.remove::<(Pos2, f64, Option<f64>)>(key));
        return;
    }
    ui.data_mut(|d| d.insert_temp(key, (at, start, up)));
    let reach = screen.width().max(screen.height());
    let eased = 1.0 - (1.0 - grow).powi(3);
    let p = ui
        .painter()
        .with_clip_rect(screen.intersect(ui.clip_rect()));
    p.circle_filled(at, reach * eased, colors().row_pressed.gamma_multiply(fade));
    ui.ctx().request_repaint();
}

/// Selection mode's check circle at `screen`: filled with a tick when `on` (growing in), a ring
/// when not.
fn check_circle(ui: &Ui, id: egui::Id, screen: egui::Rect, on: bool) {
    let grow = ui.ctx().animate_bool_with_time(id.with("check"), on, 0.15);
    let p = ui.painter();
    let c = screen.center();
    p.circle_stroke(c, 10.0, egui::Stroke::new(1.5, colors().muted));
    if grow > 0.0 {
        p.circle_filled(c, 11.0 * grow, colors().selection);
        if grow > 0.6 {
            let ink = colors().selection_text;
            let tick = [
                c + egui::vec2(-4.5, 0.0),
                c + egui::vec2(-1.5, 3.5),
                c + egui::vec2(5.0, -3.5),
            ];
            p.line_segment([tick[0], tick[1]], egui::Stroke::new(2.0, ink));
            p.line_segment([tick[1], tick[2]], egui::Stroke::new(2.0, ink));
        }
    }
}

/// How long a row is held still before its menu opens: Android's long press.
const LONG_PRESS: f64 = 0.5;

/// Whether `r` has just been held still for [`LONG_PRESS`] (true once per press). MDM's own,
/// not egui's `long_touched`: that needs the press reported as a touch and a frame drawn between
/// 0.8 s and the release, and neither held on the emulator; this one counts any press (a mouse's
/// too, in the desktop's preview) and asks for the frames it needs.
fn held_long(ui: &Ui, r: &egui::Response) -> bool {
    let key = r.id.with("held");
    if !r.is_pointer_button_down_on() {
        ui.data_mut(|d| d.remove::<(f64, bool)>(key));
        return false;
    }
    let now = ui.input(|i| i.time);
    let (start, fired) = ui
        .data(|d| d.get_temp::<(f64, bool)>(key))
        .unwrap_or((now, false));
    // Moved away from where it pressed: a scroll, not a long press.
    let moved = ui.input(|i| {
        i.pointer
            .press_origin()
            .zip(i.pointer.latest_pos())
            .is_some_and(|(a, b)| a.distance(b) > 8.0)
    });
    let fire = !fired && !moved && now - start >= LONG_PRESS;
    ui.data_mut(|d| d.insert_temp(key, (start, fired || fire || moved)));
    if !fired && !moved {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
    fire
}

/// `text` from English point `at` (its left middle; mirrored, and its right middle, right to
/// left).
pub(crate) fn lead_text(ui: &Ui, at: Pos2, text: &str, font: egui::FontId, color: egui::Color32) {
    ui.painter().text(
        winui::rect(egui::Rect::from_min_size(at, egui::Vec2::ZERO)).min,
        if winui::rtl() {
            egui::Align2::RIGHT_CENTER
        } else {
            egui::Align2::LEFT_CENTER
        },
        text,
        font,
        color,
    );
}

/// `text` cut with "…" to fit `width` in `font`.
pub(crate) fn elide(ui: &Ui, text: &str, font: egui::FontId, width: f32) -> String {
    let fits = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE)
            .size()
            .x
            <= width
    };
    if fits(text) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let s: String = chars[..mid].iter().collect::<String>() + "…";
        if fits(&s) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

/// The top bar's buttons' glyphs ([`Ico`]).
#[derive(Clone, Copy)]
enum Glyph {
    /// Three dots: the rest of the commands.
    More,
    /// A cross: closes the page ([`sheet`]), selection mode or the search.
    Close,
    /// An arrow pointing back: a page within a window goes back ([`sheet_back`]).
    Back,
    /// A box with a tick in it: Select all (selection mode).
    SelectAll,
    /// A magnifying glass: search the list.
    Search,
}

/// A square button of a top bar at English `at`, named `label` for a screen reader; true when
/// tapped.
fn bar_button(
    ui: &mut Ui,
    at: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    glyph: Glyph,
    label: &str,
) -> bool {
    let screen = winui::rect(at);
    let ico = match glyph {
        Glyph::More => Ico::More,
        Glyph::Close => Ico::Close,
        Glyph::Back => Ico::Back,
        Glyph::SelectAll => Ico::SelectAll,
        Glyph::Search => Ico::Search,
    };
    crate::phonekit::icon_button(
        ui,
        screen.center(),
        egui::Id::unique(id),
        ico,
        label,
        crate::phonekit::tones().on_surface,
    )
    .clicked()
}

/// A button of the bottom bar in selection mode at English `at`: the toolbar's icon over its
/// label; true when tapped.
fn bottom_button(ui: &mut Ui, at: egui::Rect, icon: Icon, label: &str, enabled: bool) -> bool {
    let screen = winui::rect(at);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let r = ui.interact(screen, egui::Id::unique(("phone-bottom", label)), sense);
    if r.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(screen.shrink(6.0), 8.0, colors().phone_grid);
    }
    let img = egui::Rect::from_center_size(
        pos2(screen.center().x, screen.min.y + 26.0),
        egui::vec2(24.0, 24.0),
    );
    icon.image(enabled).paint_at(ui, img);
    ui.painter().text(
        pos2(screen.center().x, screen.min.y + 50.0),
        egui::Align2::CENTER_CENTER,
        label,
        font(12.0),
        if enabled {
            colors().phone_text
        } else {
            colors().text_disabled
        },
    );
    winui::expose(&r, egui::Role::Button, label, enabled, None);
    enabled && r.clicked()
}

/// How long the menu sheet takes to slide away as it closes (seconds).
const MENU_LEAVE: f64 = 0.18;

/// A menu row's height in the sheet: Android's list item.
const MENU_ROW_H: f32 = 48.0;

/// `entries` (a popup menu of the desktop's) as a sheet over the bottom of `full`, one row a
/// finger can hit for each, under a dimmed window: a tap runs an item, opens a submenu in the
/// sheet's place (a first row goes back), or outside the sheet closes it, as Back does. Which
/// submenu is open is kept for menu `serial`.
fn menu_sheet<C: Clone>(
    ui: &mut Ui,
    full: egui::Rect,
    entries: &[MenuEntry<C>],
    serial: u64,
    leaving: f32,
) -> PopupResult<C> {
    let ctx = ui.ctx().clone();
    let path_id = egui::Id::unique(("phone-menu-path", serial));
    // Opened on a submenu (the sort button, a submenu from the drawer): this many levels in,
    // where going back closes it.
    let base_id = egui::Id::unique(("phone-menu-base", serial));
    let base: usize = ctx.data(|d| d.get_temp(base_id)).unwrap_or(0);
    let mut path: Vec<usize> = ctx.data(|d| d.get_temp(path_id)).unwrap_or_default();
    // The entries of the open submenu, and its title.
    let mut here = entries;
    let mut title: Option<&str> = None;
    for &k in &path {
        match here.get(k) {
            Some(MenuEntry::Sub(label, _, children)) => {
                title = Some(label);
                here = children;
            }
            _ => break,
        }
    }
    let rows = here.len() + usize::from(title.is_some());
    let height = (rows as f32 * MENU_ROW_H + 16.0).min(full.height() * 0.85);
    // Opening, it rises from the bottom as the window behind it dims.
    // Closing (`leaving` from 0 to 1): it slides back down as the window behind brightens,
    // and takes no touches.
    let shown = entrance(&ctx, egui::Id::unique(("phone-menu", serial)), 0.22)
        * (1.0 - (leaving.clamp(0.0, 1.0)).powi(2));
    let live = leaving <= 0.0;
    let sheet = egui::Rect::from_min_max(pos2(full.min.x, full.max.y - height), full.max)
        .translate(egui::vec2(0.0, height * (1.0 - shown)));
    let scrim = ui.interact(
        full,
        egui::Id::unique(("phone-menu-scrim", serial)),
        if live {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    ui.painter().rect_filled(
        full,
        0.0,
        egui::Color32::from_black_alpha((110.0 * shown) as u8),
    );
    ui.painter().rect_filled(
        sheet,
        egui::CornerRadius {
            nw: 16,
            ne: 16,
            sw: 0,
            se: 0,
        },
        colors().phone_surface,
    );
    let mut result = PopupResult::Open;
    let mut inside =
        ui.new_child(egui::UiBuilder::new().max_rect(sheet.shrink2(egui::vec2(0.0, 8.0))));
    egui::ScrollArea::vertical()
        .id_salt(("phone-menu", serial, path.len()))
        .auto_shrink([false, false])
        .show(&mut inside, |ui| {
            let width = ui.max_rect().width();
            if let Some(title) = title {
                let (at, r) = ui.allocate_exact_size(
                    egui::vec2(width, MENU_ROW_H),
                    if live {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    },
                );
                menu_row(
                    ui,
                    at,
                    &format!("‹  {}", menu_label(title)),
                    true,
                    false,
                    false,
                    &r,
                );
                if r.clicked() {
                    if path.len() > base {
                        path.pop();
                    } else {
                        result = PopupResult::Dismissed;
                    }
                }
            }
            for (k, e) in here.iter().enumerate() {
                if let MenuEntry::Sep = e {
                    let (at, _) =
                        ui.allocate_exact_size(egui::vec2(width, 9.0), egui::Sense::hover());
                    ui.painter().hline(
                        at.shrink2(egui::vec2(PAD, 0.0)).x_range(),
                        at.center().y,
                        egui::Stroke::new(1.0, colors().phone_grid),
                    );
                    continue;
                }
                let (label, enabled, checked, sub) = match e {
                    MenuEntry::Item(l, _, en, ch) | MenuEntry::Radio(l, _, en, ch) => {
                        (*l, *en, *ch, false)
                    }
                    MenuEntry::Sub(l, en, _) => (*l, *en, false, true),
                    MenuEntry::Sep => unreachable!(),
                };
                let sense = if enabled && live {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                let (at, r) = ui.allocate_exact_size(egui::vec2(width, MENU_ROW_H), sense);
                menu_row(ui, at, &menu_label(label), enabled, checked, sub, &r);
                if enabled && r.clicked() {
                    match e {
                        MenuEntry::Item(_, c, ..) | MenuEntry::Radio(_, c, ..) => {
                            result = PopupResult::Chosen(c.clone());
                        }
                        MenuEntry::Sub(..) => path.push(k),
                        MenuEntry::Sep => {}
                    }
                }
            }
        });
    let outside = scrim.clicked()
        && !scrim
            .interact_pointer_pos()
            .is_some_and(|p| sheet.contains(p));
    // Back: out of the submenu, else the menu closes.
    let back = live && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if back && path.len() > base {
        path.pop();
    } else if back || outside {
        result = PopupResult::Dismissed;
    }
    if matches!(result, PopupResult::Open) {
        ctx.data_mut(|d| d.insert_temp(path_id, path));
    } else {
        ctx.data_mut(|d| {
            d.remove::<Vec<usize>>(path_id);
            d.remove::<usize>(base_id);
        });
        // A frame without the sheet now: a touch is matched to the last frame's widgets, and
        // the sheet's backdrop would take the next one.
        ctx.request_repaint();
    }
    result
}

/// A menu's label in the interface language, without its access letter's `&` or the keyboard
/// shortcut some labels carry ("Move/Rename (Ctrl-M)"): a phone has no keyboard for it.
fn menu_label(label: &str) -> String {
    chrome::without_shortcut(&chrome::plain(crate::i18n::tc("menu", label)).0).to_owned()
}

/// One row of [`menu_sheet`] at `at` (screen): its label, a check mark when checked, an arrow
/// when it opens a submenu.
fn menu_row(
    ui: &Ui,
    at: egui::Rect,
    label: &str,
    enabled: bool,
    checked: bool,
    sub: bool,
    r: &egui::Response,
) {
    let p = ui.painter();
    if enabled && r.is_pointer_button_down_on() {
        p.rect_filled(at, 0.0, colors().phone_grid);
    }
    let ink = if enabled {
        colors().phone_text
    } else {
        colors().text_disabled
    };
    let rtl = winui::rtl();
    let lead = if rtl { at.max.x - PAD } else { at.min.x + PAD };
    let trail = if rtl { at.min.x + PAD } else { at.max.x - PAD };
    let dir = if rtl { -1.0 } else { 1.0 };
    let text_x = lead + dir * 28.0;
    p.text(
        pos2(text_x, at.center().y),
        if rtl {
            egui::Align2::RIGHT_CENTER
        } else {
            egui::Align2::LEFT_CENTER
        },
        label,
        font(16.0),
        ink,
    );
    let stroke = egui::Stroke::new(2.0, ink);
    if checked {
        let c = pos2(lead + dir * 9.0, at.center().y);
        p.line_segment(
            [
                c + egui::vec2(-6.0 * dir, 0.0),
                c + egui::vec2(-2.0 * dir, 4.0),
            ],
            stroke,
        );
        p.line_segment(
            [
                c + egui::vec2(-2.0 * dir, 4.0),
                c + egui::vec2(6.0 * dir, -5.0),
            ],
            stroke,
        );
    }
    if sub {
        let c = pos2(trail - dir * 4.0, at.center().y);
        p.line_segment([c + egui::vec2(-4.0 * dir, -6.0), c], stroke);
        p.line_segment([c, c + egui::vec2(-4.0 * dir, 6.0)], stroke);
    }
}

impl App {
    /// The downloads running now, each by its id and its job: what the notifications watch
    /// changes when this does (android.rs).
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) fn running_jobs(&self) -> Vec<(u64, usize)> {
        self.items
            .iter()
            .filter_map(|i| {
                let l = i.live.as_ref()?;
                Some((i.id, std::sync::Arc::as_ptr(&l.dl) as usize))
            })
            .collect()
    }

    /// The downloads running now, for the notifications' thread (android.rs `notices`), which
    /// reads their jobs while the window draws nothing.
    #[cfg(any(target_os = "android", feature = "android-core"))]
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) fn watch_list(&self) -> Vec<crate::android::notices::Watch> {
        self.items
            .iter()
            .filter_map(|i| {
                let l = i.live.as_ref()?;
                Some(crate::android::notices::Watch {
                    id: i.id,
                    name: i.file_name.clone(),
                    dest: i.dest.clone(),
                    job: l.dl.clone(),
                })
            })
            .collect()
    }
}

impl App {
    /// Whether there is work for the background runner (android.rs `background`): a download
    /// running, or a queue running with downloads still to start.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) fn background_busy(&self) -> bool {
        self.items.iter().any(|i| i.live.is_some()) || self.queues.iter().any(|q| q.running)
    }

    /// The tick the background runner gives the app with no window (android.rs): the
    /// downloads, the queues and the Scheduler, as [`App::tick`]; the commands (a shared link,
    /// a window to open) wait for the window.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) fn background_tick(&mut self, ctx: &egui::Context) {
        self.commands_wait = true;
        self.tick(ctx);
        self.commands_wait = false;
    }
}

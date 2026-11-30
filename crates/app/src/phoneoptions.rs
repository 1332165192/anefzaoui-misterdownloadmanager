//! The phone's settings that the desktop has in its Options window only, built from phonekit's
//! parts (phonesettings.rs has the pages, this their rows, forms and dialogs): Connection's
//! exceptions, download limits and DNS; Proxy / Socks; Sites Logins; Archives and Link grabber;
//! the dates and times. Every change applies at once (`App::phone_apply`), as Android's settings
//! do; a form that makes something (a login, an exception) is a sheet with its one action.

use super::phonesettings::{Section, SettingsPage};
use super::*;
use crate::app::phone::Ico;
use crate::phonekit::{
    self as kit, Dialog, DialogOut, Form, FormField, FormOut, Keyboard, Row, Trailing,
};
use crate::settings::ProxyKind;

/// What a dialog of these pages edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MoreEdit {
    DateOrder,
    Clock,
    WeekStart,
    LimitsMb,
    LimitsHours,
    Dns,
    ProxyKind,
    Subfolder,
    TestGb,
    FolderDepth,
}

/// What a form of these pages makes or changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FormKind {
    /// Connection → Exceptions: a server and its number of connections (the row's place when
    /// it edits one).
    Exception(Option<usize>),
    /// Sites Logins: a site or path, a user name and a password.
    Login(Option<usize>),
    /// Proxy / Socks → Manual: its server, port, and login.
    ProxyServer,
    /// Proxy / Socks → Automatic configuration script: its address.
    ProxyScript,
    /// Archives → Archive passwords: one password.
    ArchivePassword(Option<usize>),
    /// Link grabber → the types a folder's files are taken of.
    GrabberTypes,
}

/// A tap on one of these pages' rows.
pub(crate) enum MoreTap {
    None,
    Flip(fn(&mut Settings)),
    Edit(MoreEdit),
    Form(FormKind),
    Page(Section),
    /// Accounts' sign-in isn't a phone page yet: the desktop's Accounts page, for now.
    Accounts,
}

const DATE_ORDERS: [&str; 3] = [
    // i18n: a date's order: day first (30/10/2026)
    crate::i18n::mark("Day, month, year"),
    // i18n: a date's order: month first (10/30/2026)
    crate::i18n::mark("Month, day, year"),
    // i18n: a date's order: year first (2026-10-30)
    crate::i18n::mark("Year, month, day"),
];
const CLOCKS: [&str; 2] = [
    // i18n: a 12-hour clock, with an example
    crate::i18n::mark("12-hour (9:41 PM)"),
    // i18n: a 24-hour clock, with an example
    crate::i18n::mark("24-hour (21:41)"),
];
const WEEK_DAYS: [&str; 3] = [
    crate::i18n::mark("Sunday"),
    crate::i18n::mark("Monday"),
    crate::i18n::mark("Saturday"),
];
const PROXY_MODES: [&str; 4] = [
    crate::i18n::mark("No proxy/socks"),
    crate::i18n::mark("Use system settings"),
    crate::i18n::mark("Use automatic configuration script"),
    crate::i18n::mark("Manual proxy/socks configuration"),
];
const SUBFOLDERS: [&str; 3] = [
    crate::i18n::mark("Into a folder named after it, when it holds several things"),
    crate::i18n::mark("Always into a folder named after it"),
    crate::i18n::mark("Straight into the archive's folder"),
];

/// A label's colon taken off, for a row's title ("Date order:" → "Date order").
fn bare(s: &str) -> &str {
    s.trim_end_matches([':', '：', ' '])
}

/// A switch row: a tap anywhere flips it with `f`.
fn switch(ui: &mut Ui, tap: &mut MoreTap, title: &str, on: bool, f: fn(&mut Settings)) {
    let r = Row::new(title).trailing(Trailing::Switch(on));
    if kit::row(ui, egui::Id::unique(("phone-more-switch", title)), &r).clicked() {
        *tap = MoreTap::Flip(f);
    }
}

/// A row showing a value, opening its dialog.
fn value_row(ui: &mut Ui, tap: &mut MoreTap, title: &str, value: &str, edit: MoreEdit, on: bool) {
    let r = Row::new(title).summary(value).enabled(on);
    if kit::row(ui, egui::Id::unique(("phone-more-value", edit)), &r).clicked() {
        *tap = MoreTap::Edit(edit);
    }
}

/// An "Add ..." row at a list's end.
fn add_row(ui: &mut Ui, tap: &mut MoreTap, title: &str, form: FormKind) {
    let r = Row::new(title).icon(Ico::Plus);
    if kit::row(ui, egui::Id::unique(("phone-more-add", form)), &r).clicked() {
        *tap = MoreTap::Form(form);
    }
}

/// The archive passwords, one a line, without the empty ones.
fn passwords(s: &Settings) -> Vec<String> {
    s.archive_passwords
        .lines()
        .map(str::to_owned)
        .filter(|p| !p.is_empty())
        .collect()
}

impl App {
    /// General's dates and times (the desktop's Regional page): the system's way, or the
    /// user's own date order, clock and first day of the week, with an example.
    pub(crate) fn regional_rows(&mut self, ui: &mut Ui) -> MoreTap {
        let tr = crate::i18n::t;
        let reg = self.settings.regional;
        let mut tap = MoreTap::None;
        // i18n: Options → Regional: group box title
        kit::section_header(ui, tr("Write dates and times"));
        let r = Row::new(tr("As the system's region writes them"))
            .trailing(Trailing::Switch(!reg.custom));
        if kit::row(ui, egui::Id::unique("phone-regional-system"), &r).clicked() {
            tap = MoreTap::Flip(|s| s.regional.custom = !s.regional.custom);
        }
        let order = match reg.order {
            crate::regional::DateOrder::Dmy => 0,
            crate::regional::DateOrder::Mdy => 1,
            crate::regional::DateOrder::Ymd => 2,
        };
        let on = reg.custom;
        value_row(
            ui,
            &mut tap,
            bare(tr("Date order:")),
            tr(DATE_ORDERS[order]),
            MoreEdit::DateOrder,
            on,
        );
        value_row(
            ui,
            &mut tap,
            bare(tr("Clock:")),
            tr(CLOCKS[usize::from(reg.clock24)]),
            MoreEdit::Clock,
            on,
        );
        let day = match reg.week_start {
            1 => 1,
            6 => 2,
            _ => 0,
        };
        value_row(
            ui,
            &mut tap,
            bare(tr("First day of the week:")),
            tr(WEEK_DAYS[day]),
            MoreEdit::WeekStart,
            on,
        );
        let now = crate::clock::now().naive_local();
        let sample = crate::regional::format_with(crate::regional::effective(&reg), now);
        let sample = crate::i18n::ltr(&sample);
        let r = Row::new(bare(tr("Example:")))
            .summary(&sample)
            .enabled(false);
        kit::row(ui, egui::Id::unique("phone-regional-example"), &r);
        tap
    }

    /// Connection's rows the desktop's Connection page has: more than 32 connections, the
    /// exceptions by server, the download limits, the DNS, and the Proxy / Socks and Sites
    /// Logins pages.
    pub(crate) fn connection_more_rows(&mut self, ui: &mut Ui) -> MoreTap {
        let tr = crate::i18n::t;
        let s = self.settings.clone();
        let mut tap = MoreTap::None;
        let locked = mdm_engine::download::MAX_CONNECTIONS;
        let line = crate::i18n::fmt(
            crate::i18n::t("Allow more than {n} connections"),
            &[("n", &crate::i18n::integer(locked as u64))],
        );
        switch(ui, &mut tap, &line, s.many_connections, |s| {
            s.many_connections = !s.many_connections;
            // Locked again: what went beyond comes back to the ceiling.
            if !s.many_connections {
                let cap = mdm_engine::download::MAX_CONNECTIONS;
                s.max_connections = s.max_connections.min(cap);
                for (_, n) in &mut s.conn_exceptions {
                    *n = (*n).min(cap);
                }
            }
        });
        kit::section_header(ui, bare(tr("Exceptions:")));
        for (i, (server, n)) in s.conn_exceptions.iter().enumerate() {
            let shown = crate::i18n::ltr(server);
            let count = crate::i18n::integer(u64::from(*n));
            let r = Row::new(&shown).trailing(Trailing::Value(&count));
            if kit::row(ui, egui::Id::unique(("phone-exception", i)), &r).clicked() {
                tap = MoreTap::Form(FormKind::Exception(Some(i)));
            }
        }
        // The caps the engine learned by itself: read only, they fade on their own.
        for (host, n) in self.host_limits.learned() {
            if s.conn_exceptions
                .iter()
                .any(|(h, _)| h.eq_ignore_ascii_case(&host))
            {
                continue;
            }
            let auto = crate::i18n::fmt(
                crate::i18n::t("{n} (auto)"),
                &[("n", &crate::i18n::integer(u64::from(n)))],
            );
            let shown = crate::i18n::ltr(&host);
            let r = Row::new(&shown).trailing(Trailing::Value(&auto));
            kit::row(ui, egui::Id::unique(("phone-learned", host.as_str())), &r);
        }
        // i18n: the phone's Settings → Connection: a row that adds a server with its own number of connections
        add_row(
            ui,
            &mut tap,
            tr("Add an exception"),
            FormKind::Exception(None),
        );
        kit::section_header(ui, tr("Download limits"));
        switch(ui, &mut tap, tr("Download limits"), s.limits_on, |s| {
            s.limits_on = !s.limits_on
        });
        // i18n: the phone's Settings → Connection → Download limits: the most that may be downloaded in the time below
        let mb = format!("{} MB", crate::i18n::integer(u64::from(s.limits_mb)));
        value_row(
            ui,
            &mut tap,
            tr("Download at most"),
            &mb,
            MoreEdit::LimitsMb,
            s.limits_on,
        );
        let hours = crate::i18n::tn(u64::from(s.limits_hours), "{n} hour", "{n} hours");
        // i18n: the phone's Settings → Connection → Download limits: the time the most above counts over
        value_row(
            ui,
            &mut tap,
            tr("In every"),
            &hours,
            MoreEdit::LimitsHours,
            s.limits_on,
        );
        let r = Row::new(tr("Show warning before stopping downloads"))
            .trailing(Trailing::Switch(s.limits_warn))
            .enabled(s.limits_on);
        if kit::row(ui, egui::Id::unique("phone-limits-warn"), &r).clicked() {
            tap = MoreTap::Flip(|s| s.limits_warn = !s.limits_warn);
        }
        kit::section_header(ui, bare(tr("DNS:")));
        let names = crate::options::dns_names();
        let at = crate::options::dns_index(&s);
        let dns = names.get(at).cloned().unwrap_or_default();
        value_row(ui, &mut tap, bare(tr("DNS:")), &dns, MoreEdit::Dns, true);
        kit::section_header(ui, tr("Proxy / Socks"));
        let mode = tr(PROXY_MODES[usize::from(s.proxy_mode.min(3))]);
        let r = Row::new(tr("Proxy / Socks"))
            .summary(mode)
            .trailing(Trailing::Chevron);
        if kit::row(ui, egui::Id::unique("phone-proxy-page"), &r).clicked() {
            tap = MoreTap::Page(Section::Proxy);
        }
        let logins = crate::i18n::tn(
            s.site_logins.len() as u64,
            // i18n: the phone's Settings → Connection: how many sites have a saved login
            "{n} site",
            "{n} sites",
        );
        let r = Row::new(tr("Sites Logins"))
            .summary(&logins)
            .trailing(Trailing::Chevron);
        if kit::row(ui, egui::Id::unique("phone-logins-page"), &r).clicked() {
            tap = MoreTap::Page(Section::Logins);
        }
        let accounts = crate::i18n::tn(
            s.debrid_accounts.len() as u64,
            // i18n: the phone's Settings → Connection: how many debrid service accounts are saved
            "{n} account",
            "{n} accounts",
        );
        let r = Row::new(tr("Accounts"))
            .summary(&accounts)
            .trailing(Trailing::Chevron);
        if kit::row(ui, egui::Id::unique("phone-accounts-page"), &r).clicked() {
            tap = MoreTap::Accounts;
        }
        tap
    }

    /// Proxy / Socks: the four ways, and the manual proxy's server, type, protocols and the
    /// browser's proxy for intercepted downloads.
    pub(crate) fn proxy_rows(&mut self, ui: &mut Ui) -> MoreTap {
        let tr = crate::i18n::t;
        let s = self.settings.clone();
        let mut tap = MoreTap::None;
        for (i, label) in PROXY_MODES.iter().enumerate() {
            let r = Row::new(tr(label)).trailing(Trailing::Radio(usize::from(s.proxy_mode) == i));
            if kit::row(ui, egui::Id::unique(("phone-proxy-mode", i)), &r).clicked()
                && usize::from(s.proxy_mode) != i
            {
                tap = match i {
                    0 => MoreTap::Flip(|s| set_proxy_mode(s, 0)),
                    1 => MoreTap::Flip(|s| set_proxy_mode(s, 1)),
                    // A script or a server first asked for, when none is set.
                    2 if s.proxy_script.trim().is_empty() => MoreTap::Form(FormKind::ProxyScript),
                    2 => MoreTap::Flip(|s| set_proxy_mode(s, 2)),
                    _ if s.proxy_host.trim().is_empty() => MoreTap::Form(FormKind::ProxyServer),
                    _ => MoreTap::Flip(|s| set_proxy_mode(s, 3)),
                };
            }
        }
        if s.proxy_mode == 2 {
            kit::section_header(ui, tr("Use automatic configuration script"));
            let script = crate::i18n::ltr(s.proxy_script.trim());
            // i18n: the phone's Settings → Proxy / Socks: the automatic configuration script's address
            let r = Row::new(tr("Script address")).summary(&script);
            if kit::row(ui, egui::Id::unique("phone-proxy-script"), &r).clicked() {
                tap = MoreTap::Form(FormKind::ProxyScript);
            }
        }
        if s.proxy_mode == 3 {
            kit::section_header(ui, tr("Manual proxy/socks configuration"));
            let server = if s.proxy_port.trim().is_empty() {
                s.proxy_host.trim().to_owned()
            } else {
                format!("{}:{}", s.proxy_host.trim(), s.proxy_port.trim())
            };
            let server = crate::i18n::ltr(&server);
            // i18n: the phone's Settings → Proxy / Socks: the manual proxy's address and port (and its login)
            let r = Row::new(tr("Proxy server")).summary(&server);
            if kit::row(ui, egui::Id::unique("phone-proxy-server"), &r).clicked() {
                tap = MoreTap::Form(FormKind::ProxyServer);
            }
            let kind = s.manual_proxy().map_or(s.proxy_kind, |(k, _, _)| k);
            value_row(
                ui,
                &mut tap,
                tr("Type"),
                kind.label(),
                MoreEdit::ProxyKind,
                true,
            );
            if !kind.is_socks() {
                switch(ui, &mut tap, "http", s.proxy_http, |s| {
                    s.proxy_http = !s.proxy_http
                });
                switch(ui, &mut tap, "https", s.proxy_https, |s| {
                    s.proxy_https = !s.proxy_https
                });
            }
        }
        kit::divider(ui, kit::dp::MARGIN);
        // i18n: the phone's Settings → Proxy / Socks: the in-app browser's own proxy for the downloads it hands to MDM, when they fail without it
        let r = Row::new(tr("Use the browser's proxy for the downloads it catches"))
            .trailing(Trailing::Switch(s.proxy_from_browser));
        if kit::row(ui, egui::Id::unique("phone-proxy-browser"), &r).clicked() {
            tap = MoreTap::Flip(|s| {
                let (mode, was) = (s.proxy_mode, s.proxy_from_browser);
                s.proxy_from_browser = !s.proxy_from_browser;
                crate::options::note_proxy_choice(s, mode, was, false);
            });
        }
        tap
    }

    /// Sites Logins: each site with its user (the password never shown), tap to change or
    /// delete, and Add.
    pub(crate) fn logins_rows(&mut self, ui: &mut Ui) -> MoreTap {
        let tr = crate::i18n::t;
        let mut tap = MoreTap::None;
        let t = kit::tones();
        let w = ui.available_width();
        let note = kit::layout(
            ui,
            tr("User names and passwords for servers/sites"),
            kit::Type::BodyMedium.font(),
            t.on_surface_variant,
            w - 2.0 * kit::dp::MARGIN,
            0,
        );
        let (r, _) =
            ui.allocate_exact_size(egui::vec2(w, note.size().y + 16.0), egui::Sense::hover());
        kit::draw_from_start(ui, note, kit::start_x(r, kit::dp::MARGIN), r.min.y + 8.0);
        for (i, (site, user, _)) in self.settings.site_logins.clone().iter().enumerate() {
            let shown = crate::i18n::ltr(site);
            let r = Row::new(&shown).summary(user).icon(Ico::Shield);
            if kit::row(ui, egui::Id::unique(("phone-login", i)), &r).clicked() {
                tap = MoreTap::Form(FormKind::Login(Some(i)));
            }
        }
        // i18n: the phone's Settings → Sites Logins: a row that adds a site's user name and password
        add_row(ui, &mut tap, tr("Add a login"), FormKind::Login(None));
        tap
    }

    /// Archives and Link grabber: extracting, testing, the passwords tried, and Link grabber's
    /// look-ups and folders.
    pub(crate) fn archives_rows(&mut self, ui: &mut Ui) -> MoreTap {
        let tr = crate::i18n::t;
        let s = self.settings.clone();
        let mut tap = MoreTap::None;
        kit::section_header(ui, tr("Archives"));
        switch(
            ui,
            &mut tap,
            tr("Extract archives when their download completes"),
            s.extract_auto,
            |s| s.extract_auto = !s.extract_auto,
        );
        // Not on Android: "Then move the archives to the Trash" has no Trash there to move them
        // to (unix.rs to_trash finds no `gio` or `trash-put`), so the archives would stay.
        value_row(
            ui,
            &mut tap,
            bare(tr("What an archive holds goes:")),
            tr(SUBFOLDERS[usize::from(s.extract_subfolder.min(2))]),
            MoreEdit::Subfolder,
            true,
        );
        // The archive test, its limit as the summary.
        let gb = format!("{} GB", crate::i18n::integer(u64::from(s.test_archives_gb)));
        // i18n: the phone's Settings → Archives: a switch: each ZIP, 7z or RAR is read back whole and checked when its download completes (the largest tested is the row under it)
        let test = tr("Test archives when their download completes");
        let r = Row::new(test)
            .summary(&gb)
            .trailing(Trailing::Switch(s.test_archives));
        if kit::row(ui, egui::Id::unique("phone-test-archives"), &r).clicked() {
            tap = MoreTap::Flip(|s| s.test_archives = !s.test_archives);
        }
        // i18n: the phone's Settings → Archives: the largest archive tested when its download completes
        value_row(
            ui,
            &mut tap,
            tr("Test archives up to"),
            &gb,
            MoreEdit::TestGb,
            s.test_archives,
        );
        // Not on Android: which program extracts 7z and RAR (the app's own 7-Zip does; its
        // path inside the app means nothing to a person, and no other program can be chosen).
        kit::section_header(ui, bare(tr("Archive passwords...")));
        for (i, _) in passwords(&s).iter().enumerate() {
            // The password itself is never shown.
            let shown = "••••••••".to_owned();
            let r = Row::new(&shown).icon(Ico::Shield);
            if kit::row(ui, egui::Id::unique(("phone-archive-pw", i)), &r).clicked() {
                tap = MoreTap::Form(FormKind::ArchivePassword(Some(i)));
            }
        }
        // i18n: the phone's Settings → Archives: a row that adds a password tried on encrypted archives
        add_row(
            ui,
            &mut tap,
            tr("Add a password"),
            FormKind::ArchivePassword(None),
        );
        kit::section_header(ui, tr("Link grabber"));
        switch(
            ui,
            &mut tap,
            tr("Look links up when they arrive (name, size, online)"),
            s.grabber_check,
            |s| s.grabber_check = !s.grabber_check,
        );
        switch(
            ui,
            &mut tap,
            tr("Hide web pages"),
            s.grabber_hide_pages,
            |s| s.grabber_hide_pages = !s.grabber_hide_pages,
        );
        // Not on Android: Click'n'Load (a page posting its links to 127.0.0.1:9666) needs a
        // desktop browser on the same computer; a phone's apps can't reach MDM that way.
        let (depth_label, types_label) = folder_labels();
        value_row(
            ui,
            &mut tap,
            &depth_label,
            &crate::i18n::integer(u64::from(s.grabber_depth)),
            MoreEdit::FolderDepth,
            true,
        );
        let types = if s.grabber_types.trim().is_empty() {
            "*".to_owned()
        } else {
            s.grabber_types.trim().to_owned()
        };
        let r = Row::new(&types_label).summary(&types);
        if kit::row(ui, egui::Id::unique("phone-grabber-types"), &r).clicked() {
            tap = MoreTap::Form(FormKind::GrabberTypes);
        }
        tap
    }

    /// Acts on a tap on one of these pages' rows.
    pub(crate) fn more_tap(&mut self, tap: MoreTap, p: &mut SettingsPage) {
        let tr = crate::i18n::t;
        let s = self.settings.clone();
        match tap {
            MoreTap::None => {}
            MoreTap::Flip(f) => {
                kit::haptic();
                let mut new = s;
                f(&mut new);
                self.phone_apply(new);
            }
            MoreTap::Accounts => {
                self.options = Some(
                    crate::options::OptionsDialog::new(
                        &self.settings,
                        &self.downloads,
                        self.host_limits.learned(),
                    )
                    .on_page(7),
                );
            }
            MoreTap::Page(sec) => {
                self.phone_open(crate::app::phone::PhonePage::Settings(SettingsPage::new(
                    sec,
                )));
            }
            MoreTap::Edit(edit) => {
                let choice = |title: &str, items: &[&str], at: usize| {
                    Dialog::choice(
                        title,
                        items.iter().map(|i| tr(i).to_owned()).collect(),
                        Some(at),
                    )
                };
                let number = |title: &str, v: u64, unit: Option<&str>| {
                    Dialog::text(title, title, &v.to_string(), true, unit)
                };
                let d = match edit {
                    MoreEdit::DateOrder => choice(
                        bare(tr("Date order:")),
                        &DATE_ORDERS,
                        match s.regional.order {
                            crate::regional::DateOrder::Dmy => 0,
                            crate::regional::DateOrder::Mdy => 1,
                            crate::regional::DateOrder::Ymd => 2,
                        },
                    ),
                    MoreEdit::Clock => {
                        choice(bare(tr("Clock:")), &CLOCKS, usize::from(s.regional.clock24))
                    }
                    MoreEdit::WeekStart => choice(
                        bare(tr("First day of the week:")),
                        &WEEK_DAYS,
                        match s.regional.week_start {
                            1 => 1,
                            6 => 2,
                            _ => 0,
                        },
                    ),
                    MoreEdit::LimitsMb => {
                        number(tr("Download at most"), u64::from(s.limits_mb), Some("MB"))
                    }
                    MoreEdit::LimitsHours => number(
                        tr("In every"),
                        u64::from(s.limits_hours),
                        // i18n: a unit after a number of hours
                        Some(tr("hours")),
                    ),
                    MoreEdit::Dns => {
                        let names = crate::options::dns_names();
                        Dialog::choice(bare(tr("DNS:")), names, Some(crate::options::dns_index(&s)))
                    }
                    MoreEdit::ProxyKind => {
                        let kind = s.manual_proxy().map_or(s.proxy_kind, |(k, _, _)| k);
                        Dialog::choice(
                            tr("Type"),
                            ProxyKind::ALL
                                .iter()
                                .map(|k| k.label().to_owned())
                                .collect(),
                            ProxyKind::ALL.iter().position(|k| *k == kind),
                        )
                    }
                    MoreEdit::Subfolder => choice(
                        bare(tr("What an archive holds goes:")),
                        &SUBFOLDERS,
                        usize::from(s.extract_subfolder.min(2)),
                    ),
                    MoreEdit::TestGb => number(
                        tr("Test archives up to"),
                        u64::from(s.test_archives_gb),
                        Some("GB"),
                    ),
                    MoreEdit::FolderDepth => {
                        number(&folder_labels().0, u64::from(s.grabber_depth), None)
                    }
                };
                p.more_dialog = Some(Box::new((edit, d)));
            }
            MoreTap::Form(kind) => {
                let f = self.form_for(kind);
                p.form = Some(Box::new((kind, f)));
            }
        }
    }

    /// The form for `kind`, filled with what it changes.
    fn form_for(&self, kind: FormKind) -> Form {
        let tr = crate::i18n::t;
        let s = &self.settings;
        let save = tr("Save");
        // i18n: verb: a form's button that adds what it was filled with
        let add = tr("Add");
        match kind {
            FormKind::Exception(row) => {
                let (server, n) = row
                    .and_then(|i| s.conn_exceptions.get(i).cloned())
                    .unwrap_or_else(|| (String::new(), s.max_connections.min(8)));
                let f = Form::new(
                    // i18n: the phone's form for a server's own number of connections
                    tr("Connections to a server"),
                    vec![
                        FormField::new(tr("Server"), &server, Keyboard::Url).hint("*.example.com"),
                        FormField::new(tr("Number"), &n.to_string(), Keyboard::Number),
                    ],
                    if row.is_some() { save } else { add },
                );
                if row.is_some() { f.deletable() } else { f }
            }
            FormKind::Login(row) => {
                let (site, user, pass) = row
                    .and_then(|i| s.site_logins.get(i).cloned())
                    .unwrap_or_default();
                let f = Form::new(
                    if row.is_some() {
                        tr("Edit login")
                    } else {
                        tr("New login")
                    },
                    vec![
                        FormField::new(tr("Site/path"), &site, Keyboard::Url)
                            .hint("example.com/files"),
                        FormField::new(tr("User"), &user, Keyboard::Text),
                        FormField::new(tr("Password"), &pass, Keyboard::Text).secret(),
                    ],
                    if row.is_some() { save } else { add },
                );
                if row.is_some() { f.deletable() } else { f }
            }
            FormKind::ProxyServer => Form::new(
                tr("Proxy server"),
                vec![
                    // i18n: the phone's proxy form: the proxy's host name or address
                    FormField::new(tr("Address"), s.proxy_host.trim(), Keyboard::Url)
                        .hint("proxy.example.com"),
                    FormField::new(bare(tr("Port:")), s.proxy_port.trim(), Keyboard::Number),
                    FormField::new(tr("User"), &s.proxy_user, Keyboard::Text),
                    FormField::new(tr("Password"), &s.proxy_pass, Keyboard::Text).secret(),
                ],
                save,
            ),
            FormKind::ProxyScript => Form::new(
                tr("Use automatic configuration script"),
                vec![
                    FormField::new(tr("Script address"), s.proxy_script.trim(), Keyboard::Url)
                        .hint("http://example.com/proxy.pac"),
                ],
                save,
            ),
            FormKind::ArchivePassword(row) => {
                let pw = row
                    .and_then(|i| passwords(s).get(i).cloned())
                    .unwrap_or_default();
                let f = Form::new(
                    tr("Archive passwords..."),
                    vec![FormField::new(tr("Password"), &pw, Keyboard::Text).secret()],
                    if row.is_some() { save } else { add },
                );
                if row.is_some() { f.deletable() } else { f }
            }
            FormKind::GrabberTypes => {
                let (_, label) = folder_labels();
                Form::new(
                    &label,
                    vec![
                        FormField::new(&label, s.grabber_types.trim(), Keyboard::Text)
                            .hint("ISO ZIP"),
                    ],
                    save,
                )
                .note(tr("(separate names by spaces)"))
            }
        }
    }

    /// The open dialog or form over one of these pages, and its answer applied.
    pub(crate) fn more_dialogs(&mut self, p: &mut SettingsPage, ctx: &egui::Context) {
        if let Some(open) = &mut p.more_dialog {
            let (edit, d) = &mut **open;
            let edit = *edit;
            let out = kit::dialog(ctx, egui::Id::unique(("phone-more-dialog", edit)), d);
            let mut new = self.settings.clone();
            let range = |lo: u64, hi: u64| {
                crate::i18n::fmt(
                    crate::i18n::t("From {low} to {high}"),
                    &[
                        ("low", &crate::i18n::integer(lo)),
                        ("high", &crate::i18n::integer(hi)),
                    ],
                )
            };
            let done = match out {
                DialogOut::Open => false,
                DialogOut::Cancelled | DialogOut::Confirmed => true,
                DialogOut::Chose(k) => {
                    match edit {
                        MoreEdit::DateOrder => {
                            new.regional.order = [
                                crate::regional::DateOrder::Dmy,
                                crate::regional::DateOrder::Mdy,
                                crate::regional::DateOrder::Ymd,
                            ][k.min(2)];
                        }
                        MoreEdit::Clock => new.regional.clock24 = k == 1,
                        MoreEdit::WeekStart => new.regional.week_start = [0, 1, 6][k.min(2)],
                        MoreEdit::Dns => crate::options::set_dns_index(&mut new, k),
                        MoreEdit::ProxyKind => {
                            if let Some(kind) = ProxyKind::ALL.get(k) {
                                crate::options::choose_proxy_kind(&mut new, *kind);
                            }
                        }
                        MoreEdit::Subfolder => new.extract_subfolder = k.min(2) as u8,
                        _ => {}
                    }
                    self.phone_apply(new);
                    true
                }
                DialogOut::Text(text) => {
                    let int = text.trim().parse::<u64>().ok();
                    let ok = match edit {
                        MoreEdit::LimitsMb => int
                            .filter(|n| (1..=999_999).contains(n))
                            .map(|n| new.limits_mb = n as u32)
                            .ok_or_else(|| range(1, 999_999)),
                        MoreEdit::LimitsHours => int
                            .filter(|n| (1..=999).contains(n))
                            .map(|n| new.limits_hours = n as u32)
                            .ok_or_else(|| range(1, 999)),
                        MoreEdit::TestGb => int
                            .filter(|n| (1..=u64::from(crate::options::TEST_GB_MAX)).contains(n))
                            .map(|n| new.test_archives_gb = n as u32)
                            .ok_or_else(|| range(1, u64::from(crate::options::TEST_GB_MAX))),
                        MoreEdit::FolderDepth => {
                            let max = u64::from(mdm_engine::folder::MAX_DEPTH);
                            int.filter(|n| *n <= max)
                                .map(|n| new.grabber_depth = n as u8)
                                .ok_or_else(|| range(0, max))
                        }
                        _ => Ok(()),
                    };
                    match ok {
                        Ok(()) => {
                            self.phone_apply(new);
                            true
                        }
                        Err(why) => {
                            d.set_error(Some(why));
                            false
                        }
                    }
                }
            };
            if done {
                p.more_dialog = None;
            }
        }
        if let Some(open) = &mut p.form {
            let (kind, f) = &mut **open;
            let kind = *kind;
            let out = kit::form_sheet(ctx, egui::Id::unique(("phone-more-form", kind)), f);
            let mut new = self.settings.clone();
            let done = match out {
                FormOut::Open => false,
                FormOut::Cancelled => true,
                FormOut::Delete => {
                    match kind {
                        FormKind::Exception(Some(i)) if i < new.conn_exceptions.len() => {
                            new.conn_exceptions.remove(i);
                        }
                        FormKind::Login(Some(i)) if i < new.site_logins.len() => {
                            new.site_logins.remove(i);
                        }
                        FormKind::ArchivePassword(Some(i)) => {
                            let mut list = passwords(&new);
                            if i < list.len() {
                                list.remove(i);
                            }
                            new.archive_passwords = list.join("\n");
                        }
                        _ => {}
                    }
                    self.phone_apply(new);
                    true
                }
                FormOut::Done(v) => match self.form_done(kind, &v, &mut new) {
                    Ok(()) => {
                        self.phone_apply(new);
                        true
                    }
                    Err((i, why)) => {
                        f.set_error(i, why);
                        false
                    }
                },
            };
            if done {
                p.form = None;
            }
        }
    }

    /// A form's texts checked and put into `new`; the field that is wrong and why, else.
    fn form_done(
        &self,
        kind: FormKind,
        v: &[String],
        new: &mut Settings,
    ) -> Result<(), (usize, String)> {
        let tr = crate::i18n::t;
        let get = |i: usize| v.get(i).map(|s| s.trim().to_owned()).unwrap_or_default();
        // i18n: the phone's forms: a field that must be filled in
        let needed = || tr("Needed").to_owned();
        match kind {
            FormKind::Exception(row) => {
                let server = get(0);
                if server.is_empty() {
                    return Err((0, needed()));
                }
                let max = u64::from(new.connection_limit());
                let n = get(1)
                    .parse::<u64>()
                    .ok()
                    .filter(|n| (1..=max).contains(n))
                    .ok_or_else(|| {
                        (
                            1,
                            crate::i18n::fmt(
                                tr("From {low} to {high}"),
                                &[("low", "1"), ("high", &crate::i18n::integer(max))],
                            ),
                        )
                    })? as u32;
                match row.filter(|i| *i < new.conn_exceptions.len()) {
                    Some(i) => new.conn_exceptions[i] = (server, n),
                    None => {
                        // The same server again: its number changes.
                        match new
                            .conn_exceptions
                            .iter_mut()
                            .find(|(s, _)| s.eq_ignore_ascii_case(&server))
                        {
                            Some(e) => e.1 = n,
                            None => new.conn_exceptions.push((server, n)),
                        }
                    }
                }
            }
            FormKind::Login(row) => {
                let site = get(0);
                if site.is_empty() {
                    return Err((0, needed()));
                }
                let entry = (site, get(1), v.get(2).cloned().unwrap_or_default());
                match row.filter(|i| *i < new.site_logins.len()) {
                    Some(i) => new.site_logins[i] = entry,
                    None => new.site_logins.push(entry),
                }
            }
            FormKind::ProxyServer => {
                let host = get(0);
                if host.is_empty() {
                    return Err((0, needed()));
                }
                let port = get(1);
                if !port.is_empty() && port.parse::<u16>().ok().filter(|p| *p > 0).is_none() {
                    return Err((
                        1,
                        crate::i18n::fmt(
                            tr("From {low} to {high}"),
                            &[("low", "1"), ("high", "65535")],
                        ),
                    ));
                }
                new.proxy_host = host;
                new.proxy_port = port;
                new.proxy_user = get(2);
                new.proxy_pass = v.get(3).cloned().unwrap_or_default();
                crate::options::choose_proxy_kind(new, new.proxy_kind);
                set_proxy_mode(new, 3);
            }
            FormKind::ProxyScript => {
                let url = get(0);
                if url.is_empty() {
                    return Err((0, needed()));
                }
                new.proxy_script = url;
                set_proxy_mode(new, 2);
            }
            FormKind::ArchivePassword(row) => {
                let pw = v.first().cloned().unwrap_or_default();
                if pw.is_empty() {
                    return Err((0, needed()));
                }
                let mut list = passwords(new);
                match row.filter(|i| *i < list.len()) {
                    Some(i) => list[i] = pw,
                    None => list.push(pw),
                }
                new.archive_passwords = list.join("\n");
            }
            FormKind::GrabberTypes => new.grabber_types = get(0),
        }
        Ok(())
    }
}

/// Proxy / Socks set to `mode` (0 none, 1 system, 2 script, 3 manual) as a click on its radio
/// sets it: "No proxy/socks" chosen on purpose noted, a manual one ticked for http and https.
fn set_proxy_mode(s: &mut Settings, mode: u8) {
    let (was, from_browser) = (s.proxy_mode, s.proxy_from_browser);
    s.proxy_mode = mode.min(3);
    if s.proxy_mode == 3 {
        crate::options::tick_manual_protocols(s);
    }
    crate::options::note_proxy_choice(s, was, from_browser, true);
}

/// Link grabber's folder settings as two rows' titles: how deep a folder is read, and the file
/// types taken from it.
fn folder_labels() -> (String, String) {
    (
        // i18n: the phone's Settings → Link grabber: how many levels of subfolders are read from an FTP folder or a web server's folder listing given to Link grabber (0: the folder's own files only)
        crate::i18n::t("Folder levels read").to_owned(),
        // i18n: the phone's Settings → Link grabber: only a folder's files of these types are taken (ISO ZIP); every type when empty
        crate::i18n::t("Only these file types").to_owned(),
    )
}

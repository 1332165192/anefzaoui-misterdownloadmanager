//! Settings as a portable text (#1891): Options → Export / Import... (and the phone's Settings →
//! Export and import) write them to a file or copy them as text, and read either back. One
//! format for both, readable JSON that survives a chat or a mail:
//!
//! ```json
//! { "mdm_settings": 1, "mdm_version": "0.6.0", "settings": { "max_connections": 16, ... } }
//! ```
//!
//! Never in it ([`LEFT_OUT`]): the passwords and sign-ins (they stay in the system's keychain),
//! the download list (it has its own export), and what belongs to one computer (window places,
//! histories, what was asked once). Install IDs and crash-report state aren't settings at all
//! (crash.rs keeps them in files of their own), so nothing here can carry them.
//!
//! Reading is never applying: [`read`] takes the text apart, [`review`] works out what would
//! change (each setting, its value now and the new one), off the window's thread because it
//! looks at the disk (a folder on a network drive that is gone can take seconds), and the
//! person applies the list or not. Settings from a newer MDM are read as far as this one
//! understands them; keys it doesn't know are kept in the settings (`Settings::extra`), so they
//! are there once MDM is updated, and a value it can't read is left as it is.

use std::path::Path;

use serde_json::{Map, Value};

use crate::settings::Settings;

/// The format written now: `"mdm_settings": 1`. A text with a higher number is read as far as
/// it goes.
pub const FORMAT: u64 = 1;
/// The key that says a text is MDM's settings, its format's number.
const TAG: &str = "mdm_settings";
/// The settings file's name when it is saved (Export).
pub const FILE_NAME: &str = "mdm-settings.json";
/// The largest settings file read: a real one is some kilobytes.
pub const MAX_BYTES: u64 = 1 << 20;

/// Why a setting is never exported or imported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// A password, a sign-in, a token: kept in the system's keychain, never in a text.
    Secret,
    /// This computer's or this window's own: places, sizes, what was asked once, histories.
    Machine,
}

/// The settings never exported or imported, by their key, and why. A new setting that holds a
/// secret goes here (`a_secret_like_setting_is_never_exported` fails until it is listed, or
/// listed in [`NOT_SECRET`] with the reason it is not one).
pub const LEFT_OUT: &[(&str, Left)] = &[
    // Secrets: in the system's keychain on disk (secrets.rs), never in an export.
    ("proxy_pass", Left::Secret),
    ("archive_passwords", Left::Secret),
    ("aria2_token", Left::Secret),
    ("site_logins", Left::Secret),
    ("debrid_accounts", Left::Secret),
    // The windows as they were left on this computer's screens.
    ("window", Left::Machine),
    ("window_maximized", Left::Machine),
    ("categories_width", Left::Machine),
    ("show_categories", Left::Machine),
    ("branches", Left::Machine),
    ("view", Left::Machine),
    ("preview_width", Left::Machine),
    ("drop_target", Left::Machine),
    ("drop_target_pos", Left::Machine),
    ("grabber_size", Left::Machine),
    // How this computer draws MDM (its graphics, its desktop session).
    ("renderer", Left::Machine),
    ("window_system", Left::Machine),
    // What this copy asked once, its snooze and its last update check.
    ("language_asked", Left::Machine),
    ("helpers_asked", Left::Machine),
    ("extension_never_ask", Left::Machine),
    ("software_renderer_asked", Left::Machine),
    ("private_notice_shown", Left::Machine),
    ("complete_snoozed_until", Left::Machine),
    ("update_checked", Left::Machine),
    // The system's own registration of .torrent files and magnet links (Torrent settings set
    // it up on this computer; a value alone would only make the box say what isn't so).
    ("torrent_handler", Left::Machine),
    ("torrent_associations", Left::Machine),
    // Whether this copy asked "Keep sharing?" (#2577): its person answered here; another
    // computer's MDM asks its own person once. An import that changes Keep sharing counts as
    // the answer (`App::follow_running`).
    ("torrent_share_asked", Left::Machine),
    // The upload speeds measured on this computer's networks (by a hash of their names) for
    // the automatic upload cap (sharecap.rs): another computer's connections are its own.
    ("torrent_upload_measured", Left::Machine),
    // The addresses and folders used here: the list's, not settings.
    ("url_history", Left::Machine),
    ("folder_history", Left::Machine),
    // The certificates this computer's person chose to trust anyway (Connection → Certificate):
    // a trust decision made here, never carried to another computer or brought in from one.
    ("allowed_certs", Left::Machine),
];

/// Keys whose names look like a secret's and aren't, and why.
pub const NOT_SECRET: &[(&str, &str)] = &[
    ("show_hide_hotkey", "a keyboard shortcut"),
    (
        "video_cookies",
        "the name of the browser yt-dlp reads cookies from",
    ),
    (
        "video_cookies_profile",
        "that browser's profile name or folder",
    ),
    ("proxy_user", "the proxy's user name, never its password"),
    ("ftp_passive", "FTP's passive mode, on or off"),
];

use crate::settings::RETIRED;

/// Whether a key's name looks like it holds a secret.
pub fn secret_like(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    [
        "pass",
        "secret",
        "token",
        "credential",
        "cookie",
        "login",
        "auth",
        "key",
        "session",
    ]
    .iter()
    .any(|w| k.contains(w))
}

fn left_out(key: &str) -> bool {
    LEFT_OUT.iter().any(|(k, _)| *k == key) || RETIRED.contains(&key)
}

/// A key that goes into a text and comes out of one: none left out, and an unknown key (a newer
/// MDM's) only when its name doesn't look like a secret's.
fn carried(key: &str, known: bool) -> bool {
    !left_out(key) && (known || !secret_like(key) || NOT_SECRET.iter().any(|(k, _)| *k == key))
}

/// The settings' keys this version knows (every field, by its name in the file).
fn known_keys() -> std::collections::HashSet<String> {
    let mut s = Settings {
        complete_snoozed_until: Some(0),
        window_system: Some(crate::settings::WindowSystemPick::X11),
        interface_font: Some("font".into()),
        ..Default::default()
    };
    s.extra.clear();
    let mut keys: std::collections::HashSet<String> = crate::secrets::prepared(|| {
        serde_json::to_value(&s)
            .ok()
            .and_then(|v| v.as_object().map(|o| o.keys().cloned().collect()))
            .unwrap_or_default()
    });
    // Read only, under its old name.
    keys.insert("torrent_associations".into());
    keys
}

/// What a site rule's request header named so may hold: a sign-in.
fn secret_header(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    n == "cookie" || n == "authorization" || n == "proxy-authorization" || secret_like(&n)
}

/// An address with a sign-in in it, without it: `socks5://me:pw@host` and `me:pw@host:1080`
/// (a proxy typed without its scheme, as Options keeps it) become `socks5://host` and
/// `host:1080`. Without a scheme, only a user name with a password (`me:pw@`) is taken out,
/// unless `address` says the text is an address (a proxy's), when a user name alone is too.
fn without_login(text: &str, address: bool) -> Option<String> {
    let t = text.trim();
    if !t.contains('@') {
        return None;
    }
    if let Some((scheme, rest)) = t.split_once("://") {
        if let Ok(mut url) = url::Url::parse(t) {
            if url.username().is_empty() && url.password().is_none() {
                return None;
            }
            url.set_username("").ok()?;
            url.set_password(None).ok()?;
            return Some(url.to_string());
        }
        return without_userinfo(rest, true).map(|rest| format!("{scheme}://{rest}"));
    }
    without_userinfo(t, address)
}

/// `user:pw@host/rest` without its `user:pw@` (with `any`, `user@` too), when what follows the
/// `@` is a host (a name, an address, a port): never a part of a path or of a sentence.
fn without_userinfo(rest: &str, any: bool) -> Option<String> {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (user, host) = authority.rsplit_once('@')?;
    let host_like = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c));
    let user_like = !user.is_empty() && !user.contains(['\\', ' ', '\t']);
    (host_like && user_like && (any || user.contains(':'))).then(|| format!("{host}{tail}"))
}

/// Every string in `v` with a sign-in in it, without it ([`without_login`]).
fn scrub_logins(v: &mut Value, address: bool) {
    match v {
        Value::String(s) => {
            if let Some(clean) = without_login(s, address) {
                *s = clean;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| scrub_logins(v, address)),
        Value::Object(o) => o.values_mut().for_each(|v| scrub_logins(v, address)),
        _ => {}
    }
}

/// Whether an address carries a sign-in of its own: a query (`?passkey=…`, `?token=…`) or a
/// path part that looks like a key (a private tracker's `/0a1b…9f/announce`, a DNS service's
/// account in its DNS over HTTPS address). Such an address is the account's, not a setting.
pub fn private_address(text: &str) -> bool {
    let Ok(url) = url::Url::parse(text.trim()) else {
        return false;
    };
    url.query().is_some_and(|q| !q.is_empty())
        || url.path_segments().into_iter().flatten().any(key_like)
}

/// A part of an address that looks like a key: 16 letters and digits or more, both in it.
fn key_like(part: &str) -> bool {
    part.len() >= 16
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && part.chars().any(|c| c.is_ascii_digit())
        && part.chars().any(|c| c.is_ascii_alphabetic())
}

/// The settings that are addresses, each left out when it carries a sign-in of its own
/// ([`private_address`]); a list keeps its other entries.
const ADDRESSES: &[&str] = &[
    "torrent_extra_trackers",
    "torrent_blocklist",
    "torrent_public_trackers_url",
    "dns_doh_url",
    "proxy_script",
];

/// The settings that name a proxy: a user name in them goes too ([`without_login`]).
const PROXY_ADDRESSES: &[&str] = &["proxy_host"];

/// The settings' object as it may be carried: the keys left out gone, site rules without their
/// proxy password and secret headers, no address with a login in it. Both ways: what is written,
/// and what is read (a hand-edited text that holds a password never brings it in).
fn carried_object(
    mut o: Map<String, Value>,
    known: &std::collections::HashSet<String>,
) -> Map<String, Value> {
    o.retain(|k, _| carried(k, known.contains(k)));
    if let Some(Value::Array(rules)) = o.get_mut("site_rules") {
        for rule in rules.iter_mut().filter_map(Value::as_object_mut) {
            rule.remove("proxy_pass");
            if let Some(Value::Array(headers)) = rule.get_mut("headers") {
                headers.retain(|h| !h.get(0).and_then(Value::as_str).is_some_and(secret_header));
            }
            if let Some(proxy) = rule.get_mut("proxy") {
                scrub_logins(proxy, true);
            }
        }
    }
    for key in PROXY_ADDRESSES {
        if let Some(v) = o.get_mut(*key) {
            scrub_logins(v, true);
        }
    }
    for key in ADDRESSES {
        match o.get_mut(*key) {
            Some(Value::Array(list)) => {
                list.retain(|v| !v.as_str().is_some_and(private_address));
            }
            Some(Value::String(text)) if private_address(text) => {
                o.remove(*key);
            }
            _ => {}
        }
    }
    let mut v = Value::Object(o);
    scrub_logins(&mut v, false);
    match v {
        Value::Object(o) => o,
        _ => Map::new(),
    }
}

/// `s` with every secret emptied: what is serialized for an export is never sealed or
/// referenced anywhere (the keys are dropped as well, [`carried_object`]).
fn without_secrets(s: &Settings) -> Settings {
    let mut s = s.clone();
    s.proxy_pass.clear();
    s.archive_passwords.clear();
    s.aria2_token.clear();
    s.site_logins.clear();
    s.debrid_accounts.clear();
    for rule in &mut s.site_rules {
        rule.proxy_pass.clear();
    }
    s
}

/// The settings as an export carries them (the object under `"settings"`).
fn exported_object(s: &Settings) -> Map<String, Value> {
    let known = known_keys();
    let object = serde_json::to_value(without_secrets(s))
        .ok()
        .and_then(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
        })
        .unwrap_or_default();
    carried_object(object, &known)
}

/// The settings as the text Export writes and Copy as text copies.
pub fn export(s: &Settings) -> String {
    let mut top = Map::new();
    top.insert(TAG.into(), Value::from(FORMAT));
    top.insert("mdm_version".into(), Value::from(env!("CARGO_PKG_VERSION")));
    top.insert("settings".into(), Value::Object(exported_object(s)));
    let mut text = serde_json::to_string_pretty(&Value::Object(top)).unwrap_or_default();
    text.push('\n');
    text
}

/// A text that was read as MDM's settings ([`read`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    /// Its format's number.
    pub format: u64,
    /// The MDM that wrote it, as it says.
    pub version: Option<String>,
    /// Its settings, by key (those left out already gone).
    pub values: Map<String, Value>,
}

impl Incoming {
    /// Whether a newer MDM wrote it: a newer format, or a newer version.
    pub fn newer(&self) -> bool {
        self.format > FORMAT
            || self
                .version
                .as_deref()
                .is_some_and(|v| newer_version(v, env!("CARGO_PKG_VERSION")))
    }
}

/// Whether version `a` (`0.6.1`, `0.7.0-beta.2`) is newer than `b`, by its numbers.
fn newer_version(a: &str, b: &str) -> bool {
    let numbers = |v: &str| -> Vec<u64> {
        v.trim()
            .trim_start_matches('v')
            .split(['-', '+'])
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|n| n.parse().unwrap_or(0))
            .collect()
    };
    numbers(a) > numbers(b)
}

/// Why a text isn't read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing in it.
    Empty,
    /// Something else than MDM's settings.
    NotSettings,
    /// More than a settings file could be ([`MAX_BYTES`]).
    TooLarge,
}

impl Refused {
    /// What to tell the person.
    pub fn text(self) -> &'static str {
        match self {
            // i18n: Options → Export / Import settings: Paste text or Import from a file found nothing to read
            Refused::Empty => crate::i18n::t("There is nothing to import: the text is empty."),
            // i18n: Options → Export / Import settings: what was pasted or picked is something else than settings copied or exported from Mister Download Manager
            Refused::NotSettings => crate::i18n::t(
                "This isn't Mister Download Manager settings. Copy them with Copy as text, or save them with Export to a file, in the other MDM.",
            ),
            // i18n: Options → Export / Import settings: the file picked or the text pasted is far larger than settings are (over 1 MB)
            Refused::TooLarge => {
                crate::i18n::t("This is too large to be Mister Download Manager settings.")
            }
        }
    }
}

/// `text` read as MDM's settings: the whole text, or the one object in it (pasted from a chat or
/// a mail with words around it, or in a code block).
pub fn read(text: &str) -> Result<Incoming, Refused> {
    if text.len() as u64 > MAX_BYTES {
        return Err(Refused::TooLarge);
    }
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err(Refused::Empty);
    }
    let value: Value = serde_json::from_str(text)
        .or_else(|_| {
            let (from, to) = (text.find('{'), text.rfind('}'));
            match (from, to) {
                (Some(a), Some(b)) if a < b => serde_json::from_str(&text[a..=b]),
                _ => serde_json::from_str(""),
            }
        })
        .map_err(|_| Refused::NotSettings)?;
    let top = value.as_object().ok_or(Refused::NotSettings)?;
    let format = top
        .get(TAG)
        .and_then(Value::as_u64)
        .filter(|f| *f >= 1)
        .ok_or(Refused::NotSettings)?;
    let settings = top
        .get("settings")
        .and_then(Value::as_object)
        .ok_or(Refused::NotSettings)?;
    let known = known_keys();
    Ok(Incoming {
        format,
        version: top
            .get("mdm_version")
            .and_then(Value::as_str)
            .map(str::to_owned),
        values: carried_object(settings.clone(), &known),
    })
}

/// What a change in the review says besides its values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    None,
    /// Folders or files it names that this computer doesn't have (they may be made later: a
    /// download's folder is), and those on another computer (`\\server\share`), never looked
    /// at before Apply: looking would reach that computer. Applied all the same.
    Paths {
        missing: Vec<String>,
        network: Vec<String>,
    },
    /// A key this version doesn't know (a newer MDM's): kept for when MDM is updated.
    Kept,
    /// A value this version can't read: left as it is, not applied.
    NotRead,
}

/// One setting the import changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Its key, as the file names it.
    pub key: String,
    /// What it decides when that matters most ([`RISKY`]): shown first, under Options' name.
    pub risk: Option<Risk>,
    /// Its value now and the new one, as text ([`shown`]).
    pub now: String,
    pub new: String,
    pub note: Note,
}

/// What a setting decides that an import should not change unseen: shown first in the review,
/// each with what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// It runs a program, or has one read its own configuration.
    Runs,
    /// Where downloads are saved.
    Folders,
    /// Where MDM's connections go: a proxy, a DNS server, a site's rule, a list fetched.
    Connections,
    /// Which browser's cookies yt-dlp signs in with.
    Cookies,
    /// Other programs or devices that may reach MDM.
    Listens,
    /// Sites that may send links to MDM.
    Sites,
    /// Whether MDM asks before a download starts.
    Asks,
}

impl Risk {
    /// The review's note for it.
    pub fn text(self) -> &'static str {
        match self {
            // i18n: Import settings: what a changed setting does (the 7-Zip program, yt-dlp's own config file)
            Risk::Runs => crate::i18n::t("Runs a program"),
            // i18n: Import settings: what a changed setting does (the categories' folders)
            Risk::Folders => crate::i18n::t("Where downloads are saved"),
            // i18n: Import settings: what a changed setting does (the proxy, DNS, site rules)
            Risk::Connections => crate::i18n::t("Where MDM's connections go"),
            // i18n: Import settings: what a changed setting does (the browser whose cookies yt-dlp reads)
            Risk::Cookies => crate::i18n::t("Which browser's sign-ins yt-dlp uses"),
            // i18n: Import settings: what a changed setting does (remote control, aria2 RPC, incoming torrent connections)
            Risk::Listens => crate::i18n::t("Lets other programs or devices reach MDM"),
            // i18n: Import settings: what a changed setting does (Click'n'Load and the sites allowed to use it)
            Risk::Sites => crate::i18n::t("Which sites may send links to MDM"),
            // i18n: Import settings: what a changed setting does (the start download dialog)
            Risk::Asks => crate::i18n::t("Whether MDM asks before a download starts"),
        }
    }
}

/// The settings that decide what runs, where files go and whom MDM connects to or trusts, in
/// the order the review shows them (their names: settingsnames.rs).
const RISKY: &[(&str, Risk)] = &[
    ("seven_zip_path", Risk::Runs),
    ("ytdlp_config", Risk::Runs),
    ("category_dirs", Risk::Folders),
    ("custom_categories", Risk::Folders),
    ("one_folder", Risk::Folders),
    ("proxy_mode", Risk::Connections),
    ("proxy_from_browser", Risk::Connections),
    ("proxy_kind", Risk::Connections),
    ("proxy_host", Risk::Connections),
    ("proxy_port", Risk::Connections),
    ("proxy_user", Risk::Connections),
    ("proxy_script", Risk::Connections),
    ("proxy_remote_dns", Risk::Connections),
    ("torrent_proxy", Risk::Connections),
    ("dns_mode", Risk::Connections),
    ("dns_provider", Risk::Connections),
    ("dns_servers", Risk::Connections),
    ("dns_doh_url", Risk::Connections),
    ("dns_tls_name", Risk::Connections),
    ("dns_nextdns_id", Risk::Connections),
    ("site_rules", Risk::Connections),
    ("net_adapter", Risk::Connections),
    ("torrent_blocklist", Risk::Connections),
    ("torrent_public_trackers_url", Risk::Connections),
    ("video_cookies", Risk::Cookies),
    ("video_cookies_profile", Risk::Cookies),
    ("remote_on", Risk::Listens),
    ("remote_port", Risk::Listens),
    ("remote_listen", Risk::Listens),
    ("aria2_on", Risk::Listens),
    ("aria2_port", Risk::Listens),
    ("aria2_network", Risk::Listens),
    ("automation_api", Risk::Listens),
    ("torrent_incoming", Risk::Listens),
    ("torrent_upnp", Risk::Listens),
    ("cnl_on", Risk::Sites),
    ("cnl_sites", Risk::Sites),
    ("show_start_dialog", Risk::Asks),
];

/// What a setting decides, when it is one of [`RISKY`].
fn risk(key: &str) -> Option<Risk> {
    RISKY.iter().find(|(k, _)| *k == key).map(|(_, r)| *r)
}

impl Change {
    /// Its name in the review: Options' own, or a plain one (settingsnames.rs); a newer MDM's
    /// setting by its key.
    pub fn label(&self) -> String {
        crate::settingsnames::name(&self.key).unwrap_or_else(|| crate::i18n::ltr(&self.key))
    }

    /// The review's note: what it decides, then what to know about its value (a path, which
    /// may be long, last).
    pub fn note(&self) -> String {
        let risk = self.risk.map(Risk::text).unwrap_or_default();
        let note = note_text(&self.note);
        match (risk.is_empty(), note.is_empty()) {
            (_, true) => risk.to_owned(),
            (true, false) => note,
            (false, false) => format!("{risk} · {note}"),
        }
    }

    /// Whether its note warns (a path that isn't here or wasn't looked at, a value not read).
    pub fn warns(&self) -> bool {
        matches!(self.note, Note::Paths { .. } | Note::NotRead)
    }
}

/// What an import would change ([`review`]).
#[derive(Clone, Debug)]
pub struct Review {
    pub changes: Vec<Change>,
    /// Written by a newer MDM.
    pub newer: bool,
    /// The settings with every change applied (the changes that couldn't be read left out).
    pub settings: Settings,
    /// The settings it was worked out from: what changed since stays
    /// ([`Settings::merge_changes`]).
    pub base: Settings,
}

impl Review {
    /// How many of the changes come first, under their own heading ([`RISKY`]).
    pub fn risky(&self) -> usize {
        self.changes.iter().filter(|c| c.risk.is_some()).count()
    }

    /// How many changes Apply makes.
    pub fn applied(&self) -> usize {
        self.changes
            .iter()
            .filter(|c| c.note != Note::NotRead)
            .count()
    }
}

/// What the review asks of this computer: whether a path is there, a theme is.
pub struct Here {
    pub exists: fn(&Path) -> bool,
    pub theme: fn(&str) -> bool,
}

impl Here {
    /// This computer, as it is (asked off the window's thread: a network folder may not answer
    /// at once).
    pub fn this_computer() -> Here {
        Here {
            exists: |p| p.exists(),
            theme: |id| {
                id.is_empty()
                    || id == "classic"
                    || id == "native"
                    || crate::themefile::list().iter().any(|e| e.id == id)
            },
        }
    }
}

/// Whether a path is on another computer (`\\server\share`, `//server/share`,
/// `\\?\UNC\server\share`): looking at it would reach that computer, so it isn't looked at.
pub fn network_path(p: &str) -> bool {
    let mut c = p.trim_start().chars();
    matches!((c.next(), c.next()), (Some('\\' | '/'), Some('\\' | '/')))
}

/// The paths a setting's value names that `here` doesn't have, and those on another computer
/// (never looked at: [`network_path`]).
fn missing(key: &str, v: &Value, here: &Here) -> (Vec<String>, Vec<String>) {
    let (mut gone, mut network) = (Vec::new(), Vec::new());
    let mut path = |s: &str| {
        if s.trim().is_empty() {
        } else if network_path(s) {
            network.push(s.to_owned());
        } else if !(here.exists)(Path::new(s)) {
            gone.push(s.to_owned());
        }
    };
    match key {
        "interface_font" | "seven_zip_path" => v.as_str().into_iter().for_each(&mut path),
        // Its profile may be a name rather than a folder: only a full path is looked for.
        "video_cookies_profile" => v
            .as_str()
            .filter(|s| network_path(s) || Path::new(s).is_absolute())
            .into_iter()
            .for_each(&mut path),
        // [category, folder] pairs; [on, sound file].
        "category_dirs" | "sounds" => {
            for pair in v.as_array().into_iter().flatten() {
                pair.get(1)
                    .and_then(Value::as_str)
                    .into_iter()
                    .for_each(&mut path);
            }
        }
        "custom_categories" => {
            for c in v.as_array().into_iter().flatten() {
                c.get("folder")
                    .and_then(Value::as_str)
                    .into_iter()
                    .for_each(&mut path);
            }
        }
        "theme" => {
            if let Some(id) = v.as_str().filter(|id| !(here.theme)(id)) {
                gone.push(id.to_owned());
            }
        }
        _ => {}
    }
    (gone, network)
}

/// What importing `incoming` into `current` would change, and the settings it would make.
/// Keys `incoming` doesn't have stay as they are (an older MDM's text has fewer).
pub fn review(current: &Settings, incoming: &Incoming, here: &Here) -> Review {
    let known = known_keys();
    // In memory only, with the secrets as they are (prepared: neither sealed nor looked up),
    // so the settings made keep this computer's passwords. What is shown and compared is the
    // carried form, which has none.
    crate::secrets::prepared(|| {
        let full = serde_json::to_value(current)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let shown_now = carried_object(full.clone(), &known);
        let mut made = full.clone();
        let mut changes = Vec::new();
        for (key, new) in &incoming.values {
            let now = shown_now.get(key);
            if now == Some(new) {
                continue;
            }
            if !known.contains(key) {
                made.insert(key.clone(), new.clone());
                changes.push(Change {
                    key: key.clone(),
                    risk: None,
                    now: shown(key, now.unwrap_or(&Value::Null)),
                    new: shown(key, new),
                    note: Note::Kept,
                });
                continue;
            }
            // One key at a time: a value of the wrong kind (a newer MDM changed what it holds)
            // is left out alone, not the whole import.
            let mut trial = made.clone();
            trial.insert(key.clone(), new.clone());
            if key == "site_rules" {
                keep_rule_secrets(&mut trial, &full);
            }
            match serde_json::from_value::<Settings>(Value::Object(trial.clone())) {
                Ok(s) => {
                    // As this version reads it (a value it takes in another form compares in
                    // that form).
                    let read_back = serde_json::to_value(&s)
                        .ok()
                        .and_then(|v| v.as_object().cloned())
                        .map(|o| carried_object(o, &known))
                        .and_then(|o| o.get(key).cloned());
                    let read_back = read_back.unwrap_or(Value::Null);
                    if now == Some(&read_back) || (now.is_none() && read_back.is_null()) {
                        continue;
                    }
                    made = trial;
                    let (missing, network) = missing(key, &read_back, here);
                    changes.push(Change {
                        key: key.clone(),
                        risk: risk(key),
                        now: shown(key, now.unwrap_or(&Value::Null)),
                        new: shown(key, &read_back),
                        note: if missing.is_empty() && network.is_empty() {
                            Note::None
                        } else {
                            Note::Paths { missing, network }
                        },
                    });
                }
                Err(e) => {
                    tracing::info!("settings import: {key} not read ({e})");
                    changes.push(Change {
                        key: key.clone(),
                        risk: risk(key),
                        now: shown(key, now.unwrap_or(&Value::Null)),
                        new: shown(key, new),
                        note: Note::NotRead,
                    });
                }
            }
        }
        // What decides what runs, where files go and whom MDM trusts first, in RISKY's order;
        // the rest as the file has them.
        changes.sort_by_key(|c| {
            RISKY
                .iter()
                .position(|(k, _)| *k == c.key)
                .unwrap_or(RISKY.len())
        });
        let mut settings: Settings =
            serde_json::from_value(Value::Object(made)).unwrap_or_else(|_| current.clone());
        // As a list read at start is (store::load_from).
        settings.list_known_browsers();
        Review {
            changes,
            newer: incoming.newer(),
            settings,
            base: current.clone(),
        }
    })
}

/// The site rules in `made` keep what this computer has for the same rule (site, proxy and
/// user) that a text never carries: its proxy password, its sign-in headers.
fn keep_rule_secrets(made: &mut Map<String, Value>, full: &Map<String, Value>) {
    let ours: Vec<&Map<String, Value>> = full
        .get("site_rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .collect();
    let same = |a: &Map<String, Value>, b: &Map<String, Value>| {
        ["site", "proxy", "proxy_user"]
            .iter()
            .all(|k| a.get(*k) == b.get(*k))
    };
    if let Some(Value::Array(rules)) = made.get_mut("site_rules") {
        for rule in rules.iter_mut().filter_map(Value::as_object_mut) {
            let Some(mine) = ours.iter().find(|o| same(o, rule)) else {
                continue;
            };
            if let Some(pass) = mine.get("proxy_pass") {
                rule.insert("proxy_pass".into(), pass.clone());
            }
            let name = |h: &Value| {
                h.get(0)
                    .and_then(Value::as_str)
                    .map(str::to_ascii_lowercase)
            };
            let kept: Vec<Value> = mine
                .get("headers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|h| name(h).is_some_and(|n| secret_header(&n)))
                .cloned()
                .collect();
            if kept.is_empty() {
                continue;
            }
            let headers = rule
                .entry("headers")
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(headers) = headers {
                for h in kept {
                    if !headers.iter().any(|x| name(x) == name(&h)) {
                        headers.push(h);
                    }
                }
            }
        }
    }
}

/// The longest value text shown in the review (the whole on hover).
const SHOWN_MAX: usize = 200;

/// A setting's value as the review shows it, in words (settingsnames.rs): On / Off, a choice
/// by its name, a size in its unit, a list's entries.
pub fn shown(key: &str, v: &Value) -> String {
    let text = crate::settingsnames::value(key, v);
    if text.chars().count() > SHOWN_MAX {
        let mut cut: String = text.chars().take(SHOWN_MAX).collect();
        cut.push('…');
        cut
    } else {
        text
    }
}

/// The note column's text for a change.
pub fn note_text(note: &Note) -> String {
    match note {
        Note::None => String::new(),
        Note::Paths { missing, network } => {
            let mut parts = Vec::new();
            if let Some(path) = missing.first() {
                parts.push(crate::i18n::fmt(
                    // i18n: Import settings: the new value names a folder or file that this computer doesn't have; {path} is the first one. Applied all the same
                    crate::i18n::t("Not found on this computer: {path}"),
                    &[("path", &crate::i18n::ltr(path))],
                ));
            }
            if let Some(path) = network.first() {
                parts.push(crate::i18n::fmt(
                    // i18n: Import settings: the new value names a folder on another computer (\\server\share); it isn't looked at before Apply, as looking would reach that computer. {path} is the first one
                    crate::i18n::t("Network path, not checked: {path}"),
                    &[("path", &crate::i18n::ltr(path))],
                ));
            }
            parts.join(" · ")
        }
        // i18n: Import settings: a setting from a newer version of MDM that this version doesn't know; it is kept, and used once MDM is updated
        Note::Kept => crate::i18n::t("From a newer version: kept for later").to_owned(),
        // i18n: Import settings: a setting whose new value this version can't read; the setting stays as it is
        Note::NotRead => crate::i18n::t("Can't be read here: left as it is").to_owned(),
    }
}

/// The settings file at `path`, as text: no more than a settings file could be and one byte,
/// so a larger file is said to be too large ([`read`]) rather than not settings.
pub fn read_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
/// `path`, or when `taken` says it is, the first `name (2).json`, `name (3).json`... that isn't
/// (where a picker that doesn't ask would write over an earlier export).
pub fn free_name(path: &Path, taken: impl Fn(&Path) -> bool) -> std::path::PathBuf {
    if !taken(path) {
        return path.to_owned();
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..10_000)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|p| !taken(p))
        .unwrap_or_else(|| path.to_owned())
}

/// An import being read: the text taken apart and reviewed beside the window's thread.
pub type Pending = std::sync::mpsc::Receiver<Result<Review, String>>;

/// Review `text` (or the file at `path`, read first) against `current`, beside the window's
/// thread; the window is woken when it is done.
pub fn start_review(
    ctx: &egui::Context,
    current: &Settings,
    text: Option<String>,
    path: Option<std::path::PathBuf>,
) -> Pending {
    let (tx, rx) = std::sync::mpsc::channel();
    let current = current.clone();
    let ctx = ctx.clone();
    crate::launch::spawn("settings import", move || {
        let text = match (text, path) {
            (Some(t), _) => Ok(t),
            (None, Some(p)) => read_file(&p).map_err(|e| {
                crate::i18n::fmt(
                    // i18n: Options → Export / Import settings: Import from a file couldn't open or read the file picked; {error} is the system's reason
                    crate::i18n::t("The file could not be read: {error}"),
                    &[("error", &e.to_string())],
                )
            }),
            (None, None) => Ok(String::new()),
        };
        let out = text.and_then(|t| {
            read(&t)
                .map(|incoming| review(&current, &incoming, &Here::this_computer()))
                .map_err(|r| r.text().to_owned())
        });
        let _ = tx.send(out);
        ctx.request_repaint();
    });
    rx
}

/// What Export / Import's window (and the phone's page) are doing: a file being picked, the
/// clipboard being read, an import being reviewed, and the last thing said.
#[derive(Default)]
pub struct Transfer {
    /// Paste text: the clipboard's read asked for.
    pub pasting: Option<crate::clipboard::Ask>,
    /// An import being read.
    pub pending: Option<Pending>,
    /// What the last action did (saved, copied) or why it couldn't.
    pub said: String,
    /// Whether `said` is a failure (shown as one).
    pub failed: bool,
}

/// The file pickers' keys (`winui::start_pick`).
pub const PICK_EXPORT: &str = "settings-export";
pub const PICK_IMPORT: &str = "settings-import";

impl Transfer {
    /// Export to a file...: the save dialog, the file's name proposed.
    pub fn pick_export(ctx: &egui::Context) {
        let title = crate::i18n::t("Export settings").to_owned();
        crate::winui::start_pick(ctx, PICK_EXPORT, move || {
            crate::winui::file_dialog(&title)
                .add_filter("JSON", &["json"])
                .set_file_name(FILE_NAME)
                .save_file()
        });
    }

    /// Import from a file...: the open dialog.
    pub fn pick_import(ctx: &egui::Context) {
        let title = crate::i18n::t("Import settings").to_owned();
        crate::winui::start_pick(ctx, PICK_IMPORT, move || {
            crate::winui::file_dialog(&title)
                .add_filter("JSON", &["json", "txt"])
                .add_filter(crate::i18n::t("All files"), &["*"])
                .pick_file()
        });
    }

    /// Copy as text.
    pub fn copy(&mut self, ctx: &egui::Context, s: &Settings) {
        crate::copy_text(ctx, export(s));
        // i18n: Options → Export / Import settings: Copy as text put them on the clipboard
        self.say(
            crate::i18n::t("Copied. Paste them in the other MDM with Paste text."),
            false,
        );
    }

    /// Paste text: the clipboard asked for its text (read beside the window's thread).
    pub fn paste(&mut self) {
        self.pasting = Some(crate::clipboard::ask());
        self.said.clear();
    }

    fn say(&mut self, text: &str, failed: bool) {
        self.said = text.to_owned();
        self.failed = failed;
    }

    /// Export to a file..., the file chosen: the settings written to it, and said so.
    pub fn export_to(&mut self, path: &Path, s: &Settings) {
        match std::fs::write(path, export(s)) {
            Ok(()) => self.say(
                &crate::i18n::fmt(
                    // i18n: Options → Export / Import settings: Export to a file saved them; {file} is the file's name
                    crate::i18n::t("Saved to {file}."),
                    &[(
                        "file",
                        &crate::i18n::ltr(
                            &path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        ),
                    )],
                ),
                false,
            ),
            Err(e) => self.say(
                &crate::i18n::fmt(
                    // i18n: Options → Export / Import settings: Export to a file failed; {error} is the system's reason
                    crate::i18n::t("The settings could not be saved: {error}"),
                    &[("error", &e.to_string())],
                ),
                true,
            ),
        }
    }

    /// What came in this frame: a file picked to save or to read, the clipboard's text, a
    /// review done (returned, for the window to show).
    pub fn poll(&mut self, ctx: &egui::Context, s: &Settings) -> Option<Review> {
        if let Some(path) = crate::winui::picked(ctx, PICK_EXPORT) {
            // Android's picker gives a folder and the name proposed, and asks nothing about a
            // file already there: an earlier export is kept, this one takes the next free name.
            #[cfg(target_os = "android")]
            let path = free_name(&path, |p| p.exists());
            self.export_to(&path, s);
        }
        if let Some(path) = crate::winui::picked(ctx, PICK_IMPORT) {
            self.said.clear();
            self.pending = Some(start_review(ctx, s, None, Some(path)));
        }
        if let Some(ask) = self.pasting {
            match crate::clipboard::answer(ask) {
                None => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
                Some(text) => {
                    self.pasting = None;
                    match text {
                        Some(t) if t.len() as u64 > MAX_BYTES => {
                            self.say(Refused::TooLarge.text(), true)
                        }
                        Some(t) => self.pending = Some(start_review(ctx, s, Some(t), None)),
                        None => self.say(
                            // i18n: Options → Export / Import settings: Paste text found no text on the clipboard
                            crate::i18n::t("The clipboard holds no text. Copy the settings first."),
                            true,
                        ),
                    }
                }
            }
        }
        let done = self.pending.as_ref().map(|rx| rx.try_recv());
        match done {
            Some(Ok(Ok(review))) => {
                self.pending = None;
                if review.changes.is_empty() {
                    // i18n: Options → Export / Import settings: the imported settings are the same as these
                    self.say(
                        crate::i18n::t("These settings are already the same here."),
                        false,
                    );
                    return None;
                }
                return Some(review);
            }
            Some(Ok(Err(why))) => {
                self.pending = None;
                self.say(&why, true);
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => self.pending = None,
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            None => {}
        }
        None
    }

    /// Whether a read or a review is under way.
    pub fn busy(&self) -> bool {
        self.pasting.is_some() || self.pending.is_some()
    }
}

// The four commands, the same on the desktop and the phone.
// i18n: button (and the phone's row): Options → Export / Import settings: saves the settings in a file
pub const EXPORT_FILE: &str = crate::i18n::mark("Export to a file...");
// i18n: button (and the phone's row): Options → Export / Import settings: puts the settings on the clipboard as text, to paste in a message
pub const COPY_TEXT: &str = crate::i18n::mark("Copy as text");
// i18n: button (and the phone's row): Options → Export / Import settings: reads settings from a file, then shows what they change
pub const IMPORT_FILE: &str = crate::i18n::mark("Import from a file...");
// i18n: button (and the phone's row): Options → Export / Import settings: reads settings copied as text from the clipboard, then shows what they change
pub const PASTE_TEXT: &str = crate::i18n::mark("Paste text");

/// Never included, said under the buttons (desktop and phone).
// i18n: Options → Export / Import settings (and the phone's page): what the exported settings never hold
pub const NEVER_INCLUDED: &str = crate::i18n::mark(
    "Never included: passwords and sign-ins (they stay in the system's keychain), addresses that carry a sign-in or a private key, the download list, and what belongs to this computer, such as window positions and trusted certificates.",
);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn here() -> Here {
        Here {
            exists: |p| !p.to_string_lossy().contains("missing"),
            theme: |id| id == "classic" || id == "dark-blue",
        }
    }

    fn import(current: &Settings, text: &str) -> Review {
        review(current, &read(text).expect("read"), &here())
    }

    /// Export, then import into a fresh copy: every carried setting arrives, the review lists
    /// each one that differs from the defaults, and a second import changes nothing.
    #[test]
    fn a_round_trip_carries_every_setting() {
        let mut home = Settings {
            max_connections: 16,
            speed_limit_kb: 750,
            theme: "dark-blue".into(),
            language: Some("de".into()),
            auto_types: "ZIP RAR ISO".into(),
            category_dirs: vec![("Music".into(), "D:/Media/Music".into())],
            torrent_extra_trackers: vec!["udp://tracker.example.test:1337/announce".into()],
            regional: crate::regional::Regional {
                custom: true,
                clock24: true,
                ..Default::default()
            },
            ..Default::default()
        };
        home.site_rules.push(mdm_ipc::siterules::SiteRule {
            site: "*.example.test".into(),
            user_agent: "Agent/1".into(),
            ..Default::default()
        });
        let text = export(&home);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v[TAG], json!(FORMAT));
        assert_eq!(v["mdm_version"], json!(env!("CARGO_PKG_VERSION")));
        let work = Settings::default();
        let r = import(&work, &text);
        let keys: Vec<&str> = r.changes.iter().map(|c| c.key.as_str()).collect();
        for k in [
            "max_connections",
            "speed_limit_kb",
            "theme",
            "language",
            "auto_types",
            "category_dirs",
            "torrent_extra_trackers",
            "regional",
            "site_rules",
        ] {
            assert!(keys.contains(&k), "{k} in {keys:?}");
        }
        assert!(r.changes.iter().all(|c| c.note == Note::None));
        let s = &r.settings;
        assert_eq!(s.max_connections, 16);
        assert_eq!(s.speed_limit_kb, 750);
        assert_eq!(s.theme, "dark-blue");
        assert_eq!(s.language.as_deref(), Some("de"));
        assert_eq!(s.category_dirs, home.category_dirs);
        assert_eq!(s.site_rules, home.site_rules);
        assert_eq!(s.regional, home.regional);
        // The change reads as the person knows it.
        let c = r
            .changes
            .iter()
            .find(|c| c.key == "max_connections")
            .unwrap();
        assert_eq!((c.now.as_str(), c.new.as_str()), ("8", "16"));
        // Imported again: nothing to change.
        assert!(import(s, &text).changes.is_empty());
        // And the export of the result is the same text.
        assert_eq!(export(s), text);
    }

    /// Secrets, the download list's and the window's own state, histories: never written, and a
    /// hand-edited text that holds them never brings them in. The computer's own passwords stay.
    #[test]
    fn secrets_and_this_computers_state_stay_out() {
        let mut home = Settings {
            proxy_pass: "S3CRET-proxy".into(),
            proxy_host: "socks5://ann:S3CRET-inline@proxy.example.test".into(),
            proxy_user: "ann".into(),
            archive_passwords: "S3CRET-zip".into(),
            aria2_token: "S3CRET-aria2-token".into(),
            site_logins: vec![("a.test".into(), "me".into(), "S3CRET-login".into())],
            debrid_accounts: vec![crate::settings::DebridAccount {
                id: 1,
                user: "me".into(),
                secret: r#"{"kind":"token","token":"S3CRET-debrid"}"#.into(),
                ..Default::default()
            }],
            window: Some([10, 20, 900, 600]),
            window_maximized: true,
            url_history: vec!["https://a.test/S3CRET-history".into()],
            complete_snoozed_until: Some(5),
            update_checked: 77,
            ..Default::default()
        };
        home.site_rules.push(mdm_ipc::siterules::SiteRule {
            site: "*.example.test".into(),
            proxy: Some("127.0.0.1:3128".into()),
            proxy_user: "bob".into(),
            proxy_pass: "S3CRET-rule".into(),
            headers: vec![
                ("Authorization".into(), "Bearer S3CRET-header".into()),
                ("Cookie".into(), "sid=S3CRET-cookie".into()),
                ("X-Api-Key".into(), "S3CRET-key".into()),
                ("Accept-Language".into(), "de".into()),
            ],
            ..Default::default()
        });
        let text = export(&home);
        assert!(!text.contains("S3CRET"), "{text}");
        assert!(
            !text.contains("dpapi:") && !text.contains("keychain:"),
            "{text}"
        );
        let v: Value = serde_json::from_str(&text).unwrap();
        let s = v["settings"].as_object().unwrap();
        for (k, _) in LEFT_OUT {
            assert!(!s.contains_key(*k), "{k} exported");
        }
        assert_eq!(s["proxy_user"], json!("ann"));
        assert_eq!(
            s["site_rules"][0]["headers"],
            json!([["Accept-Language", "de"]])
        );
        assert_eq!(s["proxy_host"], json!("socks5://proxy.example.test"));
        // A text that holds them anyway (written by hand) changes none of them.
        let work = Settings {
            proxy_pass: "mine".into(),
            window: Some([1, 2, 3, 4]),
            ..Default::default()
        };
        let mut hand = v.clone();
        let o = hand["settings"].as_object_mut().unwrap();
        o.insert("proxy_pass".into(), json!("S3CRET-hand"));
        o.insert("window".into(), json!([5, 6, 7, 8]));
        o.insert(
            "site_logins".into(),
            json!([["b.test", "u", "S3CRET-hand"]]),
        );
        o.insert("brand_new_token".into(), json!("S3CRET-newer"));
        let r = import(&work, &hand.to_string());
        assert_eq!(r.settings.proxy_pass, "mine");
        assert_eq!(r.settings.window, Some([1, 2, 3, 4]));
        assert!(r.settings.site_logins.is_empty());
        assert!(!r.settings.extra.contains_key("brand_new_token"));
        for c in &r.changes {
            assert!(
                !c.new.contains("S3CRET") && !c.now.contains("S3CRET"),
                "{c:?}"
            );
        }
        // The same site rule keeps this computer's password and sign-in header for it.
        let mut work = Settings {
            site_rules: home.site_rules.clone(),
            ..Default::default()
        };
        work.site_rules[0].headers = vec![("Authorization".into(), "Bearer S3CRET-mine".into())];
        let r = import(&work, &text);
        let rule = &r.settings.site_rules[0];
        assert_eq!(rule.proxy_pass, "S3CRET-rule");
        assert_eq!(
            rule.headers,
            vec![
                ("Accept-Language".to_owned(), "de".to_owned()),
                ("Authorization".to_owned(), "Bearer S3CRET-mine".to_owned()),
            ]
        );
    }

    /// Settings with every list filled and every Option set, a secret in each place one could
    /// hide: a new list setting fails `a_secret_like_setting_is_never_exported` until it is
    /// given an entry here.
    fn every_setting_filled() -> Settings {
        let mut s = Settings {
            complete_snoozed_until: Some(1),
            window_system: Some(crate::settings::WindowSystemPick::X11),
            interface_font: Some("font.ttf".into()),
            window: Some([1, 2, 3, 4]),
            drop_target_pos: Some((1, 2)),
            grabber_size: Some([1, 2]),
            torrent_associations: Some(true),
            language: Some("de".into()),
            browsers: vec![("Brave".into(), true)],
            excluded_addresses: vec!["https://a.test/x".into()],
            category_dirs: vec![("Music".into(), "/m".into())],
            url_history: vec!["https://a.test/S3CRET-history".into()],
            folder_history: vec!["/f".into()],
            conn_exceptions: vec![("a.test".into(), 2)],
            site_logins: vec![("a.test".into(), "me".into(), "S3CRET-login".into())],
            debrid_accounts: vec![crate::settings::DebridAccount {
                id: 1,
                user: "me".into(),
                secret: "S3CRET-debrid".into(),
                ..Default::default()
            }],
            torrent_extra_trackers: vec!["https://t.test/announce?passkey=S3CRET-pk".into()],
            cnl_sites: vec![("a.test".into(), true)],
            torrent_upload_measured: vec![crate::sharecap::Measured {
                network: "0123456789abcdef".into(),
                bps: 2_000_000,
                at: 1_800_000_000,
                bounded: false,
            }],
            ..Default::default()
        };
        s.site_rules.push(mdm_ipc::siterules::SiteRule {
            site: "a.test".into(),
            proxy: Some("u:S3CRET-rule-inline@p.test:1".into()),
            proxy_user: "u".into(),
            proxy_pass: "S3CRET-rule".into(),
            headers: vec![("Authorization".into(), "S3CRET-header".into())],
            ..Default::default()
        });
        s.custom_categories.push(crate::model::CustomCategory {
            id: 1,
            name: "N".into(),
            types: "X".into(),
            sites: String::new(),
            folder: Some("f".into()),
        });
        s.allowed_certs = serde_json::from_value(json!([{
            "host": "a.test", "port": 443, "sha256": "ab".repeat(32), "problem": "untrusted"
        }]))
        .unwrap();
        s.builtin_categories = serde_json::from_value(json!([{
            "category": serde_json::to_value(crate::model::Category::Music).unwrap(),
            "name": "Tunes",
            "sites": "a.test",
        }]))
        .unwrap();
        s.proxy_pass = "S3CRET-proxy".into();
        s.proxy_host = "ann:S3CRET-inline@proxy.test".into();
        s.archive_passwords = "S3CRET-zip".into();
        s.aria2_token = "S3CRET-aria2".into();
        s.dns_doh_url = "https://doh.test/S3CRETabcdef0123456789".into();
        s.extra.clear();
        s
    }

    /// Every setting an export carries has a name in the review and its value in words
    /// (settingsnames.rs): no key, no bare number standing for a choice, no record's raw fields.
    #[test]
    fn every_setting_is_named_and_worded() {
        use crate::settingsnames as names;
        let mut s = every_setting_filled();
        s.proxy_mode = 3;
        s.dns_mode = 3;
        s.dns_provider = "custom".into();
        s.duplicate_action = 1;
        s.extract_subfolder = 2;
        s.proxy_kind = crate::settings::ProxyKind::Socks5;
        s.video_subs.langs = vec!["en".into()];
        s.remote_listen = "192.168.1.2".into();
        s.video_sound_language = "de".into();
        let carried = crate::secrets::prepared(|| exported_object(&s));
        let mut raw = Vec::new();
        for (k, v) in &carried {
            match names::how(k) {
                None => raw.push(format!("{k}: no name (settingsnames.rs NAMES)")),
                Some(how) => raw.extend(names::unworded(&how, v, k)),
            }
        }
        assert!(
            raw.is_empty(),
            "shown raw in the review:\n{}",
            raw.join("\n")
        );
        // Each name once, each a setting's.
        let known = known_keys();
        let mut seen = std::collections::HashSet::new();
        for (k, label, _) in names::NAMES {
            assert!(
                known.contains(*k) && !left_out(k),
                "{k}: not a carried setting"
            );
            assert!(seen.insert(*k), "{k}: named twice");
            assert!(!label.is_empty(), "{k}");
        }
        for (k, _) in RISKY {
            assert!(names::how(k).is_some(), "{k}: risky but unnamed");
        }
        // As the review says them.
        let said = |k: &str, v: Value| shown(k, &v);
        assert_eq!(
            said("proxy_mode", json!(3)),
            "Manual proxy/socks configuration"
        );
        assert_eq!(said("proxy_mode", json!(0)), "No proxy/socks");
        assert_eq!(said("speed_limit_on", json!(true)), "On");
        assert_eq!(said("speed_limit_kb", json!(10)), "10 KB/sec");
        assert_eq!(said("limits_hours", json!(5)), "5 hours");
        assert_eq!(said("torrent_port", json!(0)), "Any free port");
        assert_eq!(said("torrent_stop_ratio", json!(200)), "2.00");
        assert_eq!(
            said("interface_size", json!(125)),
            crate::i18n::percent(1.25, 0)
        );
        assert_eq!(said("proxy_kind", json!("socks5")), "SOCKS5");
        assert_eq!(
            said("remote_listen", json!("")),
            "Every local network address"
        );
        assert_eq!(
            said("cnl_sites", json!([["a.test", false]])),
            "a.test: Blocked"
        );
        assert_eq!(
            said(
                "custom_categories",
                json!([{"id": 4, "name": "Books", "types": "EPUB", "sites": "", "folder": "/b"}])
            ),
            "Name: Books, File types: EPUB, Folder: /b"
        );
        assert_eq!(
            Change {
                key: "max_connections".into(),
                risk: None,
                now: String::new(),
                new: String::new(),
                note: Note::None,
            }
            .label(),
            "Connections per download"
        );
    }

    /// Every setting is walked (each field set, so even one only written when set shows): a key
    /// whose name looks like a secret's must be left out (LEFT_OUT) or said not to be one
    /// (NOT_SECRET). A new secret field can't slip into exports unnoticed.
    #[test]
    fn a_secret_like_setting_is_never_exported() {
        let s = every_setting_filled();
        let every = crate::secrets::prepared(|| serde_json::to_value(&s).unwrap());
        // Every list is filled, so what its entries hold is walked too: a new list setting
        // fails here until it is given an entry above.
        for (k, v) in every.as_object().unwrap() {
            if let Value::Array(a) = v {
                assert!(!a.is_empty(), "{k}: give it an entry in this test");
            }
        }
        let mut unlisted = Vec::new();
        fn walk(v: &Value, path: &str, out: &mut Vec<String>) {
            match v {
                Value::Object(o) => {
                    for (k, v) in o {
                        let p = if path.is_empty() {
                            k.clone()
                        } else {
                            format!("{path}.{k}")
                        };
                        if secret_like(k) {
                            out.push(p.clone());
                        }
                        walk(v, &p, out);
                    }
                }
                Value::Array(a) => a.iter().for_each(|v| walk(v, &format!("{path}[]"), out)),
                _ => {}
            }
        }
        walk(&every, "", &mut unlisted);
        let exported = Value::Object(exported_object(&s));
        let mut out = Vec::new();
        walk(&exported, "", &mut out);
        let allowed = |p: &str| NOT_SECRET.iter().any(|(k, _)| *k == p);
        let leaked: Vec<&String> = out.iter().filter(|p| !allowed(p)).collect();
        assert!(
            leaked.is_empty(),
            "secret-like settings exported: {leaked:?}; list them in settingsio::LEFT_OUT \
             (or NOT_SECRET with the reason), and strip nested ones in carried_object"
        );
        // No value in it carries a sign-in: none of the markers above, no `user:password@`,
        // no address with a key of its own.
        let text = serde_json::to_string(&exported).unwrap();
        assert!(!text.contains("S3CRET"), "{text}");
        fn strings(v: &Value, out: &mut Vec<String>) {
            match v {
                Value::String(s) => out.push(s.clone()),
                Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
                Value::Object(o) => o.values().for_each(|v| strings(v, out)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        strings(&exported, &mut all);
        for text in &all {
            assert!(without_login(text, false).is_none(), "{text}");
        }
        for key in ADDRESSES {
            let mut values = Vec::new();
            strings(&exported[*key], &mut values);
            assert!(
                !values.iter().any(|v| private_address(v)),
                "{key}: {values:?}"
            );
        }
        // Every secret-like top-level field is in one of the two lists.
        for p in unlisted.iter().filter(|p| !p.contains(['.', '['])) {
            assert!(
                LEFT_OUT.iter().any(|(k, _)| k == p) || allowed(p),
                "{p}: secret-like, in neither LEFT_OUT nor NOT_SECRET"
            );
        }
    }

    /// A text from an older MDM has fewer settings: the others stay as they are (not reset to
    /// defaults), and its old forms are read as the list file's are.
    #[test]
    fn an_older_versions_settings_change_only_what_they_have() {
        let work = Settings {
            max_connections: 12,
            video_panel_scale: 120,
            ..Default::default()
        };
        let old = json!({
            "mdm_settings": 1,
            "mdm_version": "0.2.3",
            "settings": {
                "max_connections": 4,
                "user_agent": mdm_engine::agent::IE11_USER_AGENT,
                "keep_private_downloads": false,
                "ftp_pasv": false,
            }
        });
        let r = import(&work, &old.to_string());
        assert!(!r.newer);
        assert_eq!(r.settings.max_connections, 4);
        assert_eq!(r.settings.video_panel_scale, 120, "not in the text: kept");
        // IE 11's agent was the old default: read as the automatic one, unchanged here.
        assert!(r.settings.user_agent.is_empty());
        let keys: Vec<&str> = r.changes.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["max_connections"]);
    }

    /// A newer MDM's text: what this version knows is read, an unknown key is kept (in the
    /// settings, written again by the next export), and a value of a kind it can't read is left
    /// out alone.
    #[test]
    fn a_newer_versions_unknown_keys_are_kept() {
        let newer = json!({
            "mdm_settings": 2,
            "mdm_version": "99.0.0",
            "settings": {
                "max_connections": 6,
                "future_switch": true,
                "future_list": ["a", "b"],
                "speed_limit_kb": "fast",
            }
        });
        let r = import(&Settings::default(), &newer.to_string());
        assert!(r.newer);
        assert_eq!(r.settings.max_connections, 6);
        assert_eq!(
            r.settings.speed_limit_kb,
            Settings::default().speed_limit_kb
        );
        assert_eq!(r.settings.extra.get("future_switch"), Some(&json!(true)));
        let note = |k: &str| {
            r.changes
                .iter()
                .find(|c| c.key == k)
                .map(|c| c.note.clone())
        };
        assert_eq!(note("future_switch"), Some(Note::Kept));
        assert_eq!(note("future_list"), Some(Note::Kept));
        assert_eq!(note("speed_limit_kb"), Some(Note::NotRead));
        assert_eq!(r.applied(), 3);
        // Kept through the list file and the next export.
        let disk: Settings =
            serde_json::from_str(&serde_json::to_string(&r.settings).unwrap()).unwrap();
        assert_eq!(disk.extra.get("future_list"), Some(&json!(["a", "b"])));
        assert!(export(&disk).contains("future_switch"));
        // The version's numbers decide, not its letters.
        assert!(newer_version("0.10.0", "0.9.9"));
        assert!(!newer_version("0.6.0-beta.1", "0.6.0"));
    }

    /// Anything else is refused with a reason: not a crash, never a half import.
    #[test]
    fn garbage_is_not_settings() {
        for text in ["", "   \n", "\u{feff}"] {
            assert_eq!(read(text), Err(Refused::Empty));
        }
        for text in [
            "hello",
            "https://example.test/file.zip",
            "{",
            "[1, 2]",
            r#"{"settings": {"max_connections": 4}}"#,
            r#"{"mdm_settings": "one", "settings": {}}"#,
            r#"{"mdm_settings": 0, "settings": {}}"#,
            r#"{"mdm_settings": 1, "settings": [1]}"#,
            r#"{"next_id": 1, "items": [], "settings": {}}"#,
        ] {
            assert_eq!(read(text), Err(Refused::NotSettings), "{text}");
        }
        // Pasted from a chat, with words and a code block around it: read.
        let text = format!(
            "here you go:\n```json\n{}```\nbye",
            export(&Settings {
                max_connections: 3,
                ..Default::default()
            })
        );
        let r = import(&Settings::default(), &text);
        assert_eq!(r.settings.max_connections, 3);
    }

    /// Folders, files and themes this computer doesn't have are flagged, and still applied.
    #[test]
    fn missing_paths_are_flagged() {
        let home = Settings {
            category_dirs: vec![
                ("Music".into(), "/home/ann/missing/Music".into()),
                ("Video".into(), "/srv/Video".into()),
            ],
            seven_zip_path: "/opt/missing/7zz".into(),
            interface_font: Some("/fonts/here.ttf".into()),
            sounds: [
                (true, "/sounds/missing.wav".into()),
                (false, String::new()),
                (false, String::new()),
                (false, String::new()),
            ],
            theme: "gone-theme".into(),
            ..Default::default()
        };
        let r = import(&Settings::default(), &export(&home));
        let note = |k: &str| {
            r.changes
                .iter()
                .find(|c| c.key == k)
                .map(|c| c.note.clone())
        };
        let gone = |p: &str| {
            Some(Note::Paths {
                missing: vec![p.into()],
                network: Vec::new(),
            })
        };
        assert_eq!(note("category_dirs"), gone("/home/ann/missing/Music"));
        assert_eq!(note("seven_zip_path"), gone("/opt/missing/7zz"));
        assert_eq!(note("sounds"), gone("/sounds/missing.wav"));
        assert_eq!(note("theme"), gone("gone-theme"));
        assert_eq!(note("interface_font"), Some(Note::None));
        assert_eq!(r.settings.seven_zip_path, "/opt/missing/7zz");
        assert!(note_text(&gone("x").unwrap()).contains('x'));
    }

    /// A path on another computer is never looked at before Apply (looking would reach it): it
    /// is flagged as not checked, and applied as the others.
    #[test]
    fn network_paths_are_flagged_not_looked_at() {
        let here = Here {
            exists: |p| {
                assert!(
                    !network_path(&p.to_string_lossy()),
                    "looked at {}",
                    p.display()
                );
                true
            },
            theme: |_| true,
        };
        for p in [
            r"\\server\share\Music",
            "//server/share/Music",
            r"\\?\UNC\server\share\Music",
            r"\\127.0.0.1@8445\DavWWWRoot\Music",
            r"/\server\share",
        ] {
            assert!(network_path(p), "{p}");
        }
        for p in [r"C:\Music", "/home/ann/Music", r"\Music", "Music"] {
            assert!(!network_path(p), "{p}");
        }
        let home = Settings {
            category_dirs: vec![
                ("Music".into(), r"\\server\share\Music".into()),
                ("Video".into(), "/srv/Video".into()),
            ],
            seven_zip_path: "//server/tools/7z.exe".into(),
            video_cookies_profile: r"\\server\profiles\ann".into(),
            ..Default::default()
        };
        let r = review(&Settings::default(), &read(&export(&home)).unwrap(), &here);
        let note = |k: &str| {
            r.changes
                .iter()
                .find(|c| c.key == k)
                .map(|c| c.note.clone())
        };
        let unchecked = |p: &str| {
            Some(Note::Paths {
                missing: Vec::new(),
                network: vec![p.into()],
            })
        };
        assert_eq!(note("category_dirs"), unchecked(r"\\server\share\Music"));
        assert_eq!(note("seven_zip_path"), unchecked("//server/tools/7z.exe"));
        assert_eq!(
            note("video_cookies_profile"),
            unchecked(r"\\server\profiles\ann")
        );
        let c = r.changes.iter().find(|c| c.key == "category_dirs").unwrap();
        assert!(c.warns());
        assert!(c.note().contains(r"\\server\share\Music"), "{}", c.note());
        assert_eq!(
            r.settings.category_dirs, home.category_dirs,
            "applied all the same"
        );
    }

    /// A proxy's sign-in written into its address (with its scheme, or without it as Options
    /// keeps a typed `socks5://` address), a site rule's proxy's too, never leaves; an address
    /// that carries a key of its own (a private tracker's, a DNS service's account) is left out.
    #[test]
    fn sign_ins_in_addresses_stay_out() {
        assert_eq!(
            without_login("ann:S3CRET@proxy.example.test:1080", false).as_deref(),
            Some("proxy.example.test:1080")
        );
        assert_eq!(
            without_login("ann@proxy.example.test", true).as_deref(),
            Some("proxy.example.test")
        );
        assert_eq!(
            without_login("ann@example.test", false),
            None,
            "a mail address"
        );
        assert_eq!(without_login(r"C:\Users\a:b@c", false), None, "a path");
        assert_eq!(
            without_login("http://ann:S3CRET@proxy.example.test:8080/x", false).as_deref(),
            Some("http://proxy.example.test:8080/x")
        );
        let mut home = Settings {
            proxy_host: "ann:S3CRET-host@proxy.example.test".into(),
            proxy_script: "http://pac.example.test/proxy.pac?token=S3CRET-pac".into(),
            dns_doh_url: "https://doh.example.test/dns-query/S3CRETabcdef0123456789".into(),
            torrent_blocklist: "https://lists.example.test/block.p2p?key=S3CRET-bl".into(),
            torrent_extra_trackers: vec![
                "udp://tracker.example.test:1337/announce".into(),
                "https://private.example.test/0a1b2c3d4e5f6a7bS3CRET9e8d7c6b5a4/announce".into(),
                "https://private.example.test/announce.php?passkey=S3CRET".into(),
                "https://bob:S3CRET-tr@tracker.example.test/announce".into(),
            ],
            ..Default::default()
        };
        home.site_rules.push(mdm_ipc::siterules::SiteRule {
            site: "a.test".into(),
            proxy: Some("bob:S3CRET-rule@rule-proxy.example.test:3128".into()),
            ..Default::default()
        });
        let text = export(&home);
        assert!(!text.contains("S3CRET"), "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        let s = &v["settings"];
        assert_eq!(s["proxy_host"], json!("proxy.example.test"));
        assert_eq!(
            s["site_rules"][0]["proxy"],
            json!("rule-proxy.example.test:3128")
        );
        assert_eq!(
            s["torrent_extra_trackers"],
            json!([
                "udp://tracker.example.test:1337/announce",
                "https://tracker.example.test/announce"
            ])
        );
        for k in ["proxy_script", "dns_doh_url", "torrent_blocklist"] {
            assert!(s.get(k).is_none(), "{k}: {s}");
        }
        // Public addresses travel.
        let public = Settings {
            dns_doh_url: "https://dns.example.test/dns-query".into(),
            torrent_blocklist: "https://lists.example.test/level1.gz".into(),
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&export(&public)).unwrap();
        assert_eq!(
            v["settings"]["dns_doh_url"],
            json!("https://dns.example.test/dns-query")
        );
        assert_eq!(
            v["settings"]["torrent_blocklist"],
            json!("https://lists.example.test/level1.gz")
        );
        // A hand-written text can't bring one in either: this computer's own stays.
        let work = Settings {
            dns_doh_url: "https://dns.example.test/dns-query".into(),
            ..Default::default()
        };
        let hand = json!({"mdm_settings": 1, "settings": {
            "dns_doh_url": "https://doh.example.test/q?account=S3CRET",
            "proxy_host": "x:S3CRET@p.example.test",
        }});
        let r = import(&work, &hand.to_string());
        assert_eq!(r.settings.dns_doh_url, "https://dns.example.test/dns-query");
        assert_eq!(r.settings.proxy_host, "p.example.test");
    }

    /// The certificates trusted on this computer are its own decision: never exported, never
    /// imported.
    #[test]
    fn trusted_certificates_stay_on_this_computer() {
        let cert: mdm_engine::AllowedCert = serde_json::from_value(json!({
            "host": "self-signed.example.test",
            "port": 443,
            "sha256": "ab".repeat(32),
            "problem": "untrusted",
        }))
        .unwrap();
        let home = Settings {
            allowed_certs: vec![cert.clone()],
            ..Default::default()
        };
        let text = export(&home);
        assert!(!text.contains("self-signed.example.test"), "{text}");
        let mut hand: Value = serde_json::from_str(&text).unwrap();
        hand["settings"]["allowed_certs"] = serde_json::to_value(vec![cert]).unwrap();
        let r = import(&Settings::default(), &hand.to_string());
        assert!(r.settings.allowed_certs.is_empty());
        assert!(r.changes.iter().all(|c| c.key != "allowed_certs"));
    }

    /// What decides what runs, where files go and whom MDM connects to comes first, under
    /// Options' names, each with what it does; the rest follow under their keys.
    #[test]
    fn deciding_changes_come_first() {
        let home = Settings {
            max_connections: 16,
            show_start_dialog: false,
            seven_zip_path: "/opt/7zz".into(),
            proxy_host: "proxy.example.test".into(),
            remote_on: true,
            cnl_sites: vec![("a.test".into(), true)],
            ..Default::default()
        };
        let r = import(&Settings::default(), &export(&home));
        let keys: Vec<&str> = r.changes.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "seven_zip_path",
                "proxy_host",
                "remote_on",
                "cnl_sites",
                "show_start_dialog",
                "max_connections"
            ]
        );
        assert_eq!(r.risky(), 5);
        let c = &r.changes[0];
        assert_eq!(
            (c.risk, c.label().as_str()),
            (Some(Risk::Runs), "7-Zip program")
        );
        assert!(c.note().contains("Runs a program"), "{}", c.note());
        assert_eq!(r.changes[5].label(), "Connections per download");
        assert_eq!(r.changes[5].note(), "");
        // Every key in the table is a setting.
        let known = known_keys();
        for (k, _) in RISKY {
            assert!(known.contains(*k), "{k}");
        }
    }

    /// Paste text and Import from a file read no more than a settings file could be, and say
    /// so; an export beside an earlier one on a phone takes the next free name.
    #[test]
    fn too_large_and_free_names() {
        let big = format!(
            "{{\"mdm_settings\": 1, \"settings\": {{\"x\": \"{}\"}}}}",
            "a".repeat(MAX_BYTES as usize)
        );
        assert_eq!(read(&big), Err(Refused::TooLarge));
        let dir = std::env::temp_dir().join(format!("mdm-settingsio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("big.json");
        std::fs::write(&file, &big).unwrap();
        assert_eq!(read(&read_file(&file).unwrap()), Err(Refused::TooLarge));
        std::fs::remove_dir_all(&dir).unwrap();
        let at = Path::new("/d/mdm-settings.json");
        assert_eq!(free_name(at, |_| false), at);
        let taken = |p: &Path| !p.ends_with("mdm-settings (3).json");
        assert_eq!(free_name(at, taken), Path::new("/d/mdm-settings (3).json"));
    }
}

//! A DASH stream's static manifest (`.mpd`) read the way yt-dlp's generic extractor reads it,
//! for the browser's quality menu (`crates/app/src/videolookup.rs`): the qualities, codecs,
//! sizes and subtitles `yt-dlp -J` lists for the stream, without spawning Python.
//!
//! Only an optimisation: it takes only what it reads exactly as yt-dlp does — a static (`type`
//! not `dynamic`), single-`<Period>`, DRM-free MPD whose every video representation has its height
//! and either segmented media (`<SegmentTemplate media="…">` / `<SegmentList>` with
//! `<SegmentURL>`) or an explicit `yt:contentLength` on `<BaseURL>` (unfragmented files without
//! a manifest size are left to yt-dlp so `videodlg::server_sizes` can probe them). Anything else,
//! or any doubt, returns `None` and yt-dlp looks the stream up as before.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use url::Url;

use super::{Doubt, MAX_ATTRIBUTE_LINE, MAX_ATTRIBUTES, codecs, title_of, unique_ids};
use crate::resolve::{Format, Video, language_code, picture_rank, sound_rank, unnamed_tracks};

const MAX_ELEMENTS: usize = 10_000;
const MAX_DEPTH: usize = 32;
const MAX_FORMATS: usize = 200;

const YT_NS: &str = "http://youtube.com/yt/2012/10/10";
const SCTE214_NS: &str = "urn:scte:dash:scte214-extensions";

/// A parsed static DASH manifest, ready to convert into [`Video`] as yt-dlp lists it.
#[derive(Debug)]
pub struct Dash;

impl Dash {
    /// Parse a static single-period MPD manifest `text` fetched from `url` (after any redirect).
    /// Returns `None` for dynamic manifests, multi-period manifests, DRM, or anything MDM is not
    /// proven to read identically to `yt-dlp -J`.
    pub fn parse(text: &str, url: &Url) -> Option<Video> {
        let doc = parse_xml(text)?;
        if !doc.local.eq_ignore_ascii_case("MPD") {
            return None;
        }
        if doc.attr("type").is_some_and(|t| t == "dynamic") {
            return None;
        }
        let mpd_ns = doc.ns.as_deref();
        let title = title_of(url)?;

        let periods: Vec<&Node> = doc.children_named("Period", mpd_ns).collect();
        if periods.len() != 1 {
            return None;
        }
        let period = periods[0];
        let period_ms = ms_info(period, mpd_ns, MsInfo::default());

        let mut formats: Vec<DashFmt> = Vec::new();
        let mut subtitles: Vec<String> = Vec::new();
        let mut seen_keys: HashSet<DedupKey> = HashSet::new();

        for adaptation in period.children_named("AdaptationSet", mpd_ns) {
            if has_drm(adaptation, mpd_ns) {
                return None;
            }
            let adaptation_ms = ms_info(adaptation, mpd_ns, period_ms);

            for repr in adaptation.children_named("Representation", mpd_ns) {
                if has_drm(repr, mpd_ns) {
                    return None;
                }
                if repr.attr_ns(SCTE214_NS, "supplementalCodecs").is_some()
                    || adaptation
                        .attr_ns(SCTE214_NS, "supplementalCodecs")
                        .is_some()
                {
                    return None;
                }

                let mut attrs: HashMap<&str, &str> = HashMap::new();
                for (k, v) in &adaptation.attrs {
                    if k.ns.is_none() {
                        attrs.insert(&k.local, v);
                    }
                }
                for (k, v) in &repr.attrs {
                    if k.ns.is_none() {
                        attrs.insert(&k.local, v);
                    }
                }

                let mime_type = *attrs.get("mimeType")?;
                let raw_content_type = attrs
                    .get("contentType")
                    .copied()
                    .unwrap_or_else(|| mime_type.split('/').next().unwrap_or(""));

                if mime_type == "application/x-rawcc" {
                    return None;
                }

                let ext = mimetype2ext(mime_type);
                let codec_str = attrs.get("codecs").copied().unwrap_or("");
                let parsed_codecs = if raw_content_type == "text" {
                    Ok(None)
                } else {
                    codecs((!codec_str.is_empty()).then_some(codec_str))
                };

                let content_type = match raw_content_type {
                    "video" | "audio" | "text" => raw_content_type,
                    _ if matches!(mime_type, "image/avif" | "image/jpeg") => return None,
                    _ => match &parsed_codecs {
                        Ok(Some((v, _))) if v != "none" => "video",
                        Ok(Some((_, a))) if a != "none" => "audio",
                        // `wvtt` / `stpp` in non-video/audio AdaptationSets are subtitles.
                        Err(Doubt) if is_subtitle_codec(codec_str) => "text",
                        _ if matches!(ext.as_str(), "tt" | "dfxp" | "ttml" | "xml" | "json") => {
                            "text"
                        }
                        _ => return None,
                    },
                };

                let raw_lang = attrs.get("lang").copied();
                if content_type == "text" {
                    let code = raw_lang.filter(|l| !l.is_empty()).unwrap_or("und");
                    if !subtitles.iter().any(|s| s == code) {
                        subtitles.push(code.to_owned());
                    }
                    continue;
                }

                let (vcodec, acodec) = match parsed_codecs {
                    Ok(Some((v, a))) => (Some(v), Some(a)),
                    Ok(None) => (None, None),
                    Err(Doubt) => return None,
                };

                let repr_ms = ms_info(repr, mpd_ns, adaptation_ms);
                let base_url_el = repr.children_named("BaseURL", mpd_ns).next();
                let filesize = base_url_el
                    .and_then(|el| el.attr_ns(YT_NS, "contentLength"))
                    .map(py_uint)
                    .transpose()
                    .ok()?
                    .flatten()
                    .filter(|&n| n > 0);

                // Segmented representations get `protocol = "http_dash_segments"`.
                // Unfragmented `<BaseURL>` representations without `yt:contentLength` get `url`
                // probed by `videodlg::server_sizes`; leave those to yt-dlp for exact size parity.
                if !repr_ms.has_segments && filesize.is_none() {
                    return None;
                }

                let base_url_text = base_url_text(repr, adaptation, period, &doc, mpd_ns);
                let proto = if repr_ms.has_segments {
                    Proto::Dash
                } else {
                    match effective_scheme(url, &base_url_text)? {
                        "https" => Proto::Https,
                        "http" => Proto::Http,
                        _ => return None,
                    }
                };

                let width = attrs
                    .get("width")
                    .copied()
                    .map(py_uint_u32)
                    .transpose()
                    .ok()?
                    .flatten();
                let height = attrs
                    .get("height")
                    .copied()
                    .map(py_uint_u32)
                    .transpose()
                    .ok()?
                    .flatten();
                let fps = attrs
                    .get("frameRate")
                    .copied()
                    .map(py_uint_u32)
                    .transpose()
                    .ok()?
                    .flatten()
                    .filter(|&f| f > 0)
                    .map(f64::from);
                let tbr = attrs
                    .get("bandwidth")
                    .copied()
                    .map(py_uint)
                    .transpose()
                    .ok()?
                    .flatten()
                    .map(|b| b as f64 / 1000.0);
                let asr = attrs
                    .get("audioSamplingRate")
                    .copied()
                    .map(py_uint)
                    .transpose()
                    .ok()?
                    .flatten();

                let language = raw_lang
                    .filter(|l| !matches!(*l, "mul" | "und" | "zxx" | "mis"))
                    .and_then(language_code);
                if let Some(l) = raw_lang
                    && !l.is_empty()
                    && !matches!(l, "mul" | "und" | "zxx" | "mis")
                    && language.is_none()
                {
                    return None;
                }

                let raw_id = match attrs.get("id").copied() {
                    Some("") => return None,
                    Some(id) => sanitize_id(id),
                    None => content_type.to_owned(),
                };

                let fmt = DashFmt {
                    id: raw_id,
                    ext,
                    width,
                    height,
                    fps,
                    vcodec,
                    acodec,
                    tbr,
                    filesize,
                    asr,
                    proto,
                    language,
                };

                if fmt.video() && fmt.height.is_none() {
                    return None;
                }

                // `_merge_mpd_periods` merges formats sharing all fields except format_id/fragments.
                // Reject duplicates here rather than approximating its merge logic.
                let dedup = DedupKey::of(&fmt);
                if !seen_keys.insert(dedup) {
                    return None;
                }

                formats.push(fmt);
                if formats.len() > MAX_FORMATS {
                    return None;
                }
            }
        }

        if formats.is_empty() {
            return None;
        }

        let mut sorted = formats;
        sorted.sort_by(worse_first);
        let id_exts: Vec<(&str, &str)> = sorted
            .iter()
            .map(|f| (f.id.as_str(), f.ext.as_str()))
            .collect();
        let ids = unique_ids(&id_exts);

        let out_formats: Vec<Format> = sorted
            .iter()
            .zip(ids)
            .map(|(f, id)| Format {
                id,
                ext: f.ext.clone(),
                height: f.height,
                width: f.width,
                fps: f.fps,
                video: f.video(),
                audio: f.audio(),
                size: f.filesize,
                approx: f.filesize.is_none(),
                tbr: f.tbr,
                hls: false,
                vcodec: f.vcodec.clone(),
                acodec: f.acodec.clone(),
                language: f.language.clone(),
                ..Default::default()
            })
            .collect();

        if !audio_language_ties_are_harmless(&out_formats) {
            return None;
        }

        let (picked, language) = default_pick(&out_formats)?;

        Some(Video {
            title,
            duration: None,
            formats: out_formats,
            subtitles: unnamed_tracks(subtitles),
            automatic: Vec::new(),
            language,
            direct: false,
            needs_js_runtime: false,
            page_titled: false,
            picked,
        })
    }
}

/// One format parsed from a DASH representation before sorting.
#[derive(Clone, Debug)]
struct DashFmt {
    id: String,
    ext: String,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<f64>,
    vcodec: Option<String>,
    acodec: Option<String>,
    tbr: Option<f64>,
    filesize: Option<u64>,
    asr: Option<u64>,
    proto: Proto,
    language: Option<String>,
}

impl DashFmt {
    fn video(&self) -> bool {
        self.vcodec.as_deref() != Some("none")
    }

    fn audio(&self) -> bool {
        self.acodec.as_deref() != Some("none")
    }
}

/// Transport protocol rank for yt-dlp's `FormatSorter` (`https` > `http` > `http_dash_segments`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Proto {
    Dash = 5,
    Http = 7,
    Https = 8,
}

#[derive(PartialEq, Eq, Hash)]
struct DedupKey {
    ext: String,
    width: Option<u32>,
    height: Option<u32>,
    fps_bits: Option<u64>,
    vcodec: Option<String>,
    acodec: Option<String>,
    tbr_bits: Option<u64>,
    filesize: Option<u64>,
    asr: Option<u64>,
    proto: Proto,
    language: Option<String>,
}

impl DedupKey {
    fn of(f: &DashFmt) -> Self {
        Self {
            ext: f.ext.clone(),
            width: f.width,
            height: f.height,
            fps_bits: f.fps.map(f64::to_bits),
            vcodec: f.vcodec.clone(),
            acodec: f.acodec.clone(),
            tbr_bits: f.tbr.map(f64::to_bits),
            filesize: f.filesize,
            asr: f.asr,
            proto: f.proto,
            language: f.language.clone(),
        }
    }
}

/// yt-dlp's default `bv*+ba/b` pick and top-level `language` derived from the worst-first sorted
/// format list. Returns `None` if a mixed-language combination produces a multi-language string
/// (`en+de`) that we don't model directly.
fn default_pick(formats: &[Format]) -> Option<(Vec<String>, Option<String>)> {
    let best_video = formats.iter().rev().find(|f| f.video);
    let best_audio = formats.iter().rev().find(|f| f.audio && !f.video);
    let chosen: Vec<&Format> = match (best_video, best_audio) {
        (Some(v), Some(a)) if !v.audio => vec![v, a],
        (Some(v), Some(_)) => vec![v],
        (Some(v), None) => {
            let best_muxed = formats.iter().rev().find(|f| f.video && f.audio);
            vec![best_muxed.unwrap_or(v)]
        }
        (None, Some(a)) => vec![a],
        (None, None) => formats.last().into_iter().collect(),
    };
    let mut langs: Vec<&str> = Vec::new();
    for f in &chosen {
        if let Some(l) = f.language.as_deref()
            && !langs.contains(&l)
        {
            langs.push(l);
        }
    }
    if langs.len() > 1 {
        return None;
    }
    let picked = chosen.into_iter().map(|f| f.id.clone()).collect();
    let language = langs.into_iter().next().map(str::to_owned);
    Some((picked, language))
}

/// Ensure multiple audio languages never tie in `resolve::sounds` in a way that depends on tie
/// breaking between different languages unless their IDs cleanly decide it identically to yt-dlp.
fn audio_language_ties_are_harmless(formats: &[Format]) -> bool {
    let mut langs: Vec<&str> = Vec::new();
    for f in formats.iter().filter(|f| f.audio && !f.video) {
        if let Some(l) = f.language.as_deref()
            && !langs.contains(&l)
        {
            langs.push(l);
        }
    }
    if langs.len() < 2 {
        return true;
    }
    // Check that no two audio-only formats of different languages share the exact same ID after
    // sorting (would have become `<id>-0`, `<id>-1` in manifest order rather than yt-dlp's order
    // if their sort keys tied).
    let audio_only: Vec<&Format> = formats.iter().filter(|f| f.audio && !f.video).collect();
    for w in audio_only.windows(2) {
        let base_a = w[0]
            .id
            .rsplit_once('-')
            .map_or(w[0].id.as_str(), |(b, _)| b);
        let base_b = w[1]
            .id
            .rsplit_once('-')
            .map_or(w[1].id.as_str(), |(b, _)| b);
        if base_a == base_b && w[0].language != w[1].language && w[0].id != w[1].id {
            return false;
        }
    }
    true
}

/// yt-dlp's `FormatSorter` order for DASH formats, worst first.
fn worse_first(a: &DashFmt, b: &DashFmt) -> Ordering {
    let maybe_f64 = |x: Option<f64>, y: Option<f64>| match (x, y) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (x, y) => x.is_some().cmp(&y.is_some()),
    };
    let maybe_u64 = |x: Option<u64>, y: Option<u64>| match (x, y) {
        (Some(x), Some(y)) => x.cmp(&y),
        (x, y) => x.is_some().cmp(&y.is_some()),
    };
    let res = |f: &DashFmt| {
        [f.width, f.height]
            .into_iter()
            .flatten()
            .filter(|v| *v > 0)
            .min()
            .unwrap_or(0)
    };
    let vext_rank = |f: &DashFmt| -> u8 {
        if !f.video() {
            return 0;
        }
        match f.ext.as_str() {
            "mp4" => 6,
            "mov" => 5,
            "webm" => 4,
            "flv" => 3,
            "" => 1,
            _ => 2,
        }
    };
    let aext_rank = |f: &DashFmt| -> u8 {
        if f.video() || !f.audio() {
            return 0;
        }
        match f.ext.as_str() {
            "m4a" => 8,
            "aac" => 7,
            "mp3" => 6,
            "ogg" => 5,
            "opus" => 4,
            "webm" | "weba" => 3,
            "" => 1,
            _ => 2,
        }
    };

    a.video()
        .cmp(&b.video())
        .then(res(a).cmp(&res(b)))
        .then(maybe_f64(a.fps, b.fps))
        .then(picture_rank(a.vcodec.as_deref()).cmp(&picture_rank(b.vcodec.as_deref())))
        .then(sound_rank(a.acodec.as_deref()).cmp(&sound_rank(b.acodec.as_deref())))
        .then(maybe_u64(a.filesize, b.filesize))
        .then(maybe_f64(a.tbr, b.tbr))
        .then(maybe_u64(a.asr, b.asr))
        .then(a.proto.cmp(&b.proto))
        .then(vext_rank(a).cmp(&vext_rank(b)))
        .then(aext_rank(a).cmp(&aext_rank(b)))
        .then(a.audio().cmp(&b.audio()))
        .then(a.id.cmp(&b.id))
}

/// Sanitize `format_id` like yt-dlp's `re.sub(r'[\s,/+\[\]()]', '_', format_id)`.
fn sanitize_id(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_whitespace() || matches!(c, ',' | '/' | '+' | '[' | ']' | '(' | ')') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// Whether `codecs` names a subtitle codec (`stpp` or `wvtt`).
fn is_subtitle_codec(s: &str) -> bool {
    s.split(',').map(str::trim).any(|c| {
        let head = c.split('.').next().unwrap_or(c).to_ascii_lowercase();
        matches!(head.as_str(), "stpp" | "wvtt")
    })
}

/// yt-dlp's `mimetype2ext` table (`yt_dlp/utils/_utils.py`).
fn mimetype2ext(mt: &str) -> String {
    let base = mt
        .split(';')
        .next()
        .unwrap_or(mt)
        .trim()
        .to_ascii_lowercase();
    let subtype = base.rsplit_once('/').map_or(base.as_str(), |(_, s)| s);
    let suffix = subtype.rsplit('+').next().unwrap_or(subtype);

    let lookup = |key: &str| -> Option<&'static str> {
        Some(match key {
            "3gpp" => "3gp",
            "mp2t" => "ts",
            "mp4" => "mp4",
            "mpeg" => "mpeg",
            "mpegurl" => "m3u8",
            "quicktime" => "mov",
            "webm" => "webm",
            "vp9" => "vp9",
            "video/ogg" => "ogv",
            "x-flv" => "flv",
            "x-m4v" => "m4v",
            "x-matroska" => "mkv",
            "x-mng" => "mng",
            "x-mp4-fragmented" => "mp4",
            "x-ms-asf" => "asf",
            "x-ms-wmv" => "wmv",
            "x-msvideo" => "avi",
            "vnd.dlna.mpeg-tts" => "mpeg",
            "dash+xml" => "mpd",
            "f4m+xml" | "hds+xml" => "f4m",
            "vnd.apple.mpegurl" | "x-mpegurl" => "m3u8",
            "vnd.ms-sstr+xml" => "ism",
            "audio/mp4" | "x-m4a" => "m4a",
            "audio/mpeg" => "mp3",
            "audio/webm" => "webm",
            "audio/x-matroska" => "mka",
            "audio/x-mpegurl" => "m3u",
            "aacp" | "x-aac" => "aac",
            "flac" | "x-flac" => "flac",
            "midi" => "mid",
            "ogg" => "ogg",
            "wav" | "wave" | "x-wav" => "wav",
            "x-realaudio" => "ra",
            "avif" => "avif",
            "bmp" | "x-ms-bmp" => "bmp",
            "gif" => "gif",
            "jpeg" => "jpg",
            "png" => "png",
            "svg+xml" => "svg",
            "tiff" => "tif",
            "vnd.wap.wbmp" => "wbmp",
            "webp" => "webp",
            "x-icon" => "ico",
            "x-jng" => "jng",
            "filmstrip+json" => "fs",
            "smptett+xml" => "tt",
            "ttaf+xml" => "dfxp",
            "ttml+xml" => "ttml",
            "x-ms-sami" => "sami",
            "x-subrip" | "x-srt" => "srt",
            "gzip" => "gz",
            "json" => "json",
            "xml" => "xml",
            "zip" => "zip",
            _ => return None,
        })
    };

    lookup(&base)
        .or_else(|| lookup(subtype))
        .or_else(|| lookup(suffix))
        .map(str::to_owned)
        .unwrap_or_else(|| subtype.replace('+', "."))
}

fn has_drm(el: &Node, mpd_ns: Option<&str>) -> bool {
    el.children_named("ContentProtection", mpd_ns)
        .next()
        .is_some()
}

#[derive(Clone, Copy, Default)]
struct MsInfo {
    has_segments: bool,
}

fn ms_info(el: &Node, mpd_ns: Option<&str>, parent: MsInfo) -> MsInfo {
    let mut info = parent;
    if let Some(sl) = el.children_named("SegmentList", mpd_ns).next() {
        if sl.children_named("SegmentURL", mpd_ns).next().is_some() {
            info.has_segments = true;
        }
    } else if let Some(st) = el.children_named("SegmentTemplate", mpd_ns).next()
        && st.attr("media").is_some_and(|m| !m.is_empty())
    {
        info.has_segments = true;
    }
    info
}

fn base_url_text(
    repr: &Node,
    adaptation: &Node,
    period: &Node,
    mpd: &Node,
    mpd_ns: Option<&str>,
) -> String {
    let mut base = String::new();
    for el in [repr, adaptation, period, mpd] {
        if let Some(b) = el.children_named("BaseURL", mpd_ns).next() {
            let txt = b.text.trim();
            if !txt.is_empty() {
                base = format!("{txt}{base}");
                if base.starts_with("http://") || base.starts_with("https://") {
                    break;
                }
            }
        }
    }
    base
}

fn effective_scheme<'a>(mpd_url: &'a Url, base_url: &str) -> Option<&'a str> {
    if base_url.starts_with("https://") {
        Some("https")
    } else if base_url.starts_with("http://") {
        Some("http")
    } else {
        Some(mpd_url.scheme())
    }
}

/// Strict unsigned integer matching Python's `int_or_none`: `Ok(None)` when non-integer (`30000/1001`),
/// `Err(Doubt)` when non-ASCII or containing `_` (which Python `int()` accepts and Rust does not).
fn py_uint(s: &str) -> Result<Option<u64>, Doubt> {
    let s = s.trim();
    if !s.is_ascii() || s.contains('_') {
        return Err(Doubt);
    }
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    s.parse::<u64>().map(Some).map_err(|_| Doubt)
}

fn py_uint_u32(s: &str) -> Result<Option<u32>, Doubt> {
    match py_uint(s)? {
        Some(n) => u32::try_from(n).map(Some).map_err(|_| Doubt),
        None => Ok(None),
    }
}

// ---- Minimal, bounded, linear-time XML parser --------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct QName {
    ns: Option<String>,
    local: String,
}

#[derive(Debug)]
struct Node {
    ns: Option<String>,
    local: String,
    attrs: Vec<(QName, String)>,
    children: Vec<Node>,
    text: String,
}

impl Node {
    fn attr(&self, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k.ns.is_none() && k.local == local)
            .map(|(_, v)| v.as_str())
    }

    fn attr_ns(&self, ns: &str, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k.ns.as_deref() == Some(ns) && k.local == local)
            .map(|(_, v)| v.as_str())
    }

    fn children_named<'a>(
        &'a self,
        local: &'a str,
        ns: Option<&'a str>,
    ) -> impl Iterator<Item = &'a Node> {
        self.children
            .iter()
            .filter(move |c| c.local == local && c.ns.as_deref() == ns)
    }
}

struct XmlFrame {
    raw_name: String,
    ns: Option<String>,
    local: String,
    attrs: Vec<(QName, String)>,
    children: Vec<Node>,
    text: String,
    ns_bindings: HashMap<Option<String>, String>,
}

fn parse_xml(input: &str) -> Option<Node> {
    if input.starts_with('\u{feff}') {
        return None;
    }
    let b = input.as_bytes();
    let mut i = skip_ws(b, 0);

    // Optional XML declaration `<?xml ...?>`.
    if b[i..].starts_with(b"<?xml") && b.get(i + 5).is_some_and(|c| c.is_ascii_whitespace()) {
        let end = find_bytes(&b[i + 5..], b"?>")?;
        let decl = &input[i + 5..i + 5 + end];
        if !valid_xml_decl(decl) {
            return None;
        }
        i = i + 5 + end + 2;
    }

    let mut stack: Vec<XmlFrame> = Vec::new();
    let mut root: Option<Node> = None;
    let mut elements = 0usize;

    while i < b.len() {
        if b[i] != b'<' {
            let next = b[i..]
                .iter()
                .position(|&c| c == b'<')
                .map_or(b.len(), |p| i + p);
            let txt = unescape_xml(&input[i..next])?;
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&txt);
            } else if !txt.trim().is_empty() {
                return None;
            }
            i = next;
            continue;
        }

        if b[i..].starts_with(b"<!--") {
            let end = find_bytes(&b[i + 4..], b"-->")?;
            // XML forbids `--` inside comments.
            if b[i + 4..i + 4 + end].windows(2).any(|w| w == b"--") {
                return None;
            }
            i = i + 4 + end + 3;
            continue;
        }

        if b[i..].starts_with(b"<![CDATA[") {
            if stack.is_empty() {
                return None;
            }
            let end = find_bytes(&b[i + 9..], b"]]>")?;
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&input[i + 9..i + 9 + end]);
            }
            i = i + 9 + end + 3;
            continue;
        }

        if b[i..].starts_with(b"<!") {
            // `<!DOCTYPE`, `<!ENTITY`, etc. are refused.
            return None;
        }

        if b[i..].starts_with(b"<?") {
            let end = find_bytes(&b[i + 2..], b"?>")?;
            i = i + 2 + end + 2;
            continue;
        }

        if b[i..].starts_with(b"</") {
            let close_start = i + 2;
            let tag_end = find_tag_end(b, close_start)?;
            let raw = input[close_start..tag_end].trim_end();
            let frame = stack.pop()?;
            if raw != frame.raw_name {
                return None;
            }
            let node = Node {
                ns: frame.ns,
                local: frame.local,
                attrs: frame.attrs,
                children: frame.children,
                text: frame.text,
            };
            if let Some(parent) = stack.last_mut() {
                parent.children.push(node);
            } else {
                root = Some(node);
            }
            i = tag_end + 1;
            continue;
        }

        // Opening or self-closing tag.
        if root.is_some() {
            return None;
        }
        elements += 1;
        if elements > MAX_ELEMENTS || stack.len() >= MAX_DEPTH {
            return None;
        }
        let tag_end = find_tag_end(b, i + 1)?;
        if tag_end - i > MAX_ATTRIBUTE_LINE {
            return None;
        }
        let mut inside = &input[i + 1..tag_end];
        let self_closing = inside.ends_with('/');
        if self_closing {
            inside = &inside[..inside.len() - 1];
        }
        let (raw_name, raw_attrs) = parse_open_tag(inside)?;
        let mut ns_bindings: HashMap<Option<String>, String> = HashMap::new();
        let mut raw_non_ns: Vec<(&str, String)> = Vec::new();
        for (k, v) in raw_attrs {
            if k == "xmlns" {
                if ns_bindings.insert(None, v).is_some() {
                    return None;
                }
            } else if let Some(prefix) = k.strip_prefix("xmlns:") {
                if prefix.is_empty() || v.is_empty() {
                    return None;
                }
                if ns_bindings.insert(Some(prefix.to_owned()), v).is_some() {
                    return None;
                }
            } else {
                raw_non_ns.push((k, v));
            }
        }

        let resolve_ns = |prefix: Option<&str>| -> Option<String> {
            let key = prefix.map(str::to_owned);
            if let Some(uri) = ns_bindings.get(&key) {
                return (!uri.is_empty()).then(|| uri.clone());
            }
            for frame in stack.iter().rev() {
                if let Some(uri) = frame.ns_bindings.get(&key) {
                    return (!uri.is_empty()).then(|| uri.clone());
                }
            }
            None
        };

        let (el_prefix, el_local) = split_qname(raw_name)?;
        let el_ns = match el_prefix {
            Some(p) => Some(resolve_ns(Some(p))?),
            None => resolve_ns(None),
        };

        let mut attrs: Vec<(QName, String)> = Vec::with_capacity(raw_non_ns.len());
        let mut seen_qnames: HashSet<QName> = HashSet::with_capacity(raw_non_ns.len());
        for (k, v) in raw_non_ns {
            let (ap, al) = split_qname(k)?;
            let ans = match ap {
                Some(p) => Some(resolve_ns(Some(p))?),
                None => None,
            };
            let qn = QName {
                ns: ans,
                local: al.to_owned(),
            };
            if !seen_qnames.insert(qn.clone()) {
                return None;
            }
            attrs.push((qn, v));
        }

        if self_closing {
            let node = Node {
                ns: el_ns,
                local: el_local.to_owned(),
                attrs,
                children: Vec::new(),
                text: String::new(),
            };
            if let Some(parent) = stack.last_mut() {
                parent.children.push(node);
            } else {
                root = Some(node);
            }
        } else {
            stack.push(XmlFrame {
                raw_name: raw_name.to_owned(),
                ns: el_ns,
                local: el_local.to_owned(),
                attrs,
                children: Vec::new(),
                text: String::new(),
                ns_bindings,
            });
        }
        i = tag_end + 1;
    }

    if !stack.is_empty() {
        return None;
    }
    root
}

fn valid_xml_decl(decl: &str) -> bool {
    let mut rest = decl.trim();
    while !rest.is_empty() {
        let eq = match rest.find('=') {
            Some(p) => p,
            None => return false,
        };
        let key = rest[..eq].trim();
        rest = rest[eq + 1..].trim_start();
        let quote = match rest.as_bytes().first().copied() {
            Some(q @ (b'"' | b'\'')) => q as char,
            _ => return false,
        };
        rest = &rest[1..];
        let close = match rest.find(quote) {
            Some(p) => p,
            None => return false,
        };
        let val = &rest[..close];
        if key == "encoding" && !matches!(val.to_ascii_lowercase().as_str(), "utf-8" | "utf8") {
            return false;
        }
        rest = rest[close + 1..].trim_start();
    }
    true
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_tag_end(b: &[u8], mut i: usize) -> Option<usize> {
    let start = i;
    let mut quote: Option<u8> = None;
    while i < b.len() {
        if i - start > MAX_ATTRIBUTE_LINE {
            return None;
        }
        match (quote, b[i]) {
            (None, q @ (b'"' | b'\'')) => quote = Some(q),
            (Some(q), c) if c == q => quote = None,
            (None, b'>') => return Some(i),
            (None, b'<') => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_open_tag(s: &str) -> Option<(&str, Vec<(&str, String)>)> {
    let s = s.trim();
    let name_end = s.find(|c: char| c.is_ascii_whitespace()).unwrap_or(s.len());
    let name = &s[..name_end];
    if name.is_empty() {
        return None;
    }
    let mut rest = s[name_end..].trim_start();
    let mut attrs = Vec::new();
    while !rest.is_empty() {
        if attrs.len() >= MAX_ATTRIBUTES {
            return None;
        }
        let eq = rest.find('=')?;
        let key = rest[..eq].trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            return None;
        }
        let after_eq = rest[eq + 1..].trim_start();
        let quote = match after_eq.as_bytes().first().copied() {
            Some(q @ (b'"' | b'\'')) => q as char,
            _ => return None,
        };
        let val_start = &after_eq[1..];
        let close = val_start.find(quote)?;
        let val = unescape_xml(&val_start[..close])?;
        attrs.push((key, val));
        let after_val = &val_start[close + 1..];
        if !after_val.is_empty() && !after_val.starts_with(|c: char| c.is_ascii_whitespace()) {
            return None;
        }
        rest = after_val.trim_start();
    }
    Some((name, attrs))
}

fn split_qname(s: &str) -> Option<(Option<&str>, &str)> {
    if s.is_empty() || s.contains(|c: char| c.is_ascii_whitespace()) {
        return None;
    }
    match s.split_once(':') {
        Some((p, l)) => {
            if p.is_empty() || l.is_empty() || l.contains(':') {
                None
            } else {
                Some((Some(p), l))
            }
        }
        None => Some((None, s)),
    }
}

fn unescape_xml(s: &str) -> Option<String> {
    if !s.contains('&') {
        return Some(s.to_owned());
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let semi = after.find(';')?;
        let ent = &after[..semi];
        match ent {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                let code = u32::from_str_radix(&ent[2..], 16).ok()?;
                out.push(char::from_u32(code)?);
            }
            _ if ent.starts_with('#') => {
                let code = ent[1..].parse::<u32>().ok()?;
                out.push(char::from_u32(code)?);
            }
            _ => return None,
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::{choices, choices_by_language, sub_choices};
    use std::path::PathBuf;

    fn fixture(case: &str, file: &str) -> String {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/dash")
            .join(case)
            .join(file);
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    const CORPUS: [(&str, &str); 9] = [
        ("basic", "http://127.0.0.1:8095/basic.mpd"),
        ("webm", "http://127.0.0.1:8095/webm.mpd"),
        ("timeline", "http://127.0.0.1:8095/timeline.mpd"),
        ("content_length", "http://127.0.0.1:8095/content_length.mpd"),
        ("muxed", "http://127.0.0.1:8095/muxed.mpd"),
        ("dup_ids", "http://127.0.0.1:8095/dup_ids.mpd"),
        ("portrait", "http://127.0.0.1:8095/my%20clip.mpd"),
        ("multilang", "http://127.0.0.1:8095/multilang.mpd"),
        // Redirected from /redirect/basic.mpd to /basic.mpd: title comes from final URL.
        ("redirect", "http://127.0.0.1:8095/basic.mpd"),
    ];

    /// What MDM reads of each static MPD manifest matches `yt-dlp -J` (2026.10.26) exactly:
    /// title, formats in the same order (IDs, widths, heights, frame rates, extensions, codecs,
    /// sizes, approx flags, bitrates, languages), top-level `language`, default `picked` formats,
    /// subtitles, and therefore identical `choices`, `choices_by_language`, and `sub_choices`.
    #[test]
    fn streams_are_read_as_yt_dlp_lists_them() {
        for (case, address) in CORPUS {
            let url = Url::parse(address).unwrap();
            let ours = Dash::parse(&fixture(case, "manifest.mpd"), &url)
                .unwrap_or_else(|| panic!("{case}: not read"));
            let theirs = crate::resolve::parse(fixture(case, "ytdlp.json").as_bytes()).unwrap();
            let ids = |v: &Video| v.formats.iter().map(|f| f.id.clone()).collect::<Vec<_>>();
            assert_eq!(ids(&ours), ids(&theirs), "{case}: order");
            assert_eq!(
                ours,
                Video {
                    page_titled: false,
                    ..theirs.clone()
                },
                "{case}"
            );
            for merge in [false, true] {
                assert_eq!(
                    choices(&ours, merge),
                    choices(&theirs, merge),
                    "{case}, merge {merge}"
                );
                for pref in [None, Some("en"), Some("de"), Some("fr")] {
                    assert_eq!(
                        choices_by_language(&ours, merge, pref),
                        choices_by_language(&theirs, merge, pref),
                        "{case}, merge {merge}, pref {pref:?}"
                    );
                }
            }
            assert_eq!(
                sub_choices(&ours, "de"),
                sub_choices(&theirs, "de"),
                "{case}"
            );
        }
    }

    const PLAIN_MPD: &str = concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\">\n",
        "  <Period>\n",
        "    <AdaptationSet mimeType=\"video/mp4\">\n",
        "      <Representation id=\"v720\" bandwidth=\"2000000\" width=\"1280\" height=\"720\" codecs=\"avc1.4d401f\">\n",
        "        <SegmentTemplate media=\"v-$Number$.m4s\" duration=\"4\" timescale=\"1\"/>\n",
        "      </Representation>\n",
        "    </AdaptationSet>\n",
        "    <AdaptationSet mimeType=\"audio/mp4\">\n",
        "      <Representation id=\"a128\" bandwidth=\"128000\" codecs=\"mp4a.40.2\">\n",
        "        <SegmentTemplate media=\"a-$Number$.m4s\" duration=\"4\" timescale=\"1\"/>\n",
        "      </Representation>\n",
        "    </AdaptationSet>\n",
        "  </Period>\n",
        "</MPD>\n",
    );

    fn read_mpd(xml: &str) -> Option<Video> {
        let url = Url::parse("https://cdn.test/v/stream.mpd").unwrap();
        Dash::parse(xml, &url)
    }

    #[test]
    fn a_plain_dash_stream_is_read() {
        let v = read_mpd(PLAIN_MPD).unwrap();
        assert_eq!(v.title, "stream");
        assert_eq!(v.duration, None);
        assert_eq!(v.picked, ["v720", "a128"]);
        assert_eq!(v.formats[0].ext, "m4a");
        assert!(!v.formats[0].hls);
        let labels: Vec<String> = choices(&v, true).into_iter().map(|c| c.label).collect();
        assert_eq!(
            labels,
            [
                "720p MP4 · H.264",
                "Audio only original M4A",
                "Audio only MP3 VBR",
                "Audio only MP3 320 kbps",
                "Audio only MP3 256 kbps",
                "Audio only MP3 192 kbps",
                "Audio only MP3 128 kbps",
                "Audio only OPUS",
                "Audio only FLAC",
            ]
        );
    }

    #[test]
    fn what_is_left_to_yt_dlp() {
        // Dynamic (live) manifest.
        assert!(read_mpd(&PLAIN_MPD.replace("type=\"static\"", "type=\"dynamic\"")).is_none());

        // DRM ContentProtection on AdaptationSet or Representation.
        let drm_as = PLAIN_MPD.replace(
            "<AdaptationSet mimeType=\"video/mp4\">",
            "<AdaptationSet mimeType=\"video/mp4\"><ContentProtection schemeIdUri=\"urn:mpeg:dash:mp4protection:2011\"/>",
        );
        assert!(read_mpd(&drm_as).is_none());
        let drm_repr = PLAIN_MPD.replace(
            "<SegmentTemplate media=\"v-$Number$.m4s\"",
            "<ContentProtection schemeIdUri=\"urn:uuid:edef8ba9\"/><SegmentTemplate media=\"v-$Number$.m4s\"",
        );
        assert!(read_mpd(&drm_repr).is_none());

        // Zero or multiple Periods.
        assert!(
            read_mpd("<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\"/>").is_none()
        );
        let two_periods = PLAIN_MPD.replace(
            "</MPD>",
            "  <Period><AdaptationSet mimeType=\"video/mp4\"><Representation id=\"v2\" bandwidth=\"1000000\" width=\"640\" height=\"360\" codecs=\"avc1.42e01e\"><SegmentTemplate media=\"x-$Number$.m4s\" duration=\"4\"/></Representation></AdaptationSet></Period>\n</MPD>",
        );
        assert!(read_mpd(&two_periods).is_none());

        // HDR codecs and scte214:supplementalCodecs.
        for hdr in ["dvh1.05.06", "av01.0.09M.10", "vp09.02.10.10"] {
            assert!(
                read_mpd(&PLAIN_MPD.replace("avc1.4d401f", hdr)).is_none(),
                "{hdr}"
            );
        }
        let scte = PLAIN_MPD.replace(
            "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\"",
            "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:scte214=\"urn:scte:dash:scte214-extensions\"",
        ).replace(
            "codecs=\"avc1.4d401f\"",
            "codecs=\"avc1.4d401f\" scte214:supplementalCodecs=\"dvh1.08.06\"",
        );
        assert!(read_mpd(&scte).is_none());

        // Missing height on a video representation, or missing codecs on audio (which yt-dlp
        // leaves with vcodec=None).
        assert!(read_mpd(&PLAIN_MPD.replace("height=\"720\"", "")).is_none());
        assert!(read_mpd(&PLAIN_MPD.replace("codecs=\"mp4a.40.2\"", "")).is_none());

        // Missing mimeType.
        assert!(read_mpd(&PLAIN_MPD.replace("mimeType=\"video/mp4\"", "")).is_none());

        // Unfragmented <BaseURL> without yt:contentLength (and SegmentBase without segments):
        // left to yt-dlp so `videodlg::server_sizes` can probe the file size.
        let unfragmented = concat!(
            "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\">",
            "<Period><AdaptationSet mimeType=\"video/mp4\">",
            "<Representation id=\"v720\" bandwidth=\"2000000\" width=\"1280\" height=\"720\" codecs=\"avc1.4d401f\">",
            "<BaseURL>v720.mp4</BaseURL>",
            "<SegmentBase indexRange=\"0-999\"><Initialization range=\"0-500\"/></SegmentBase>",
            "</Representation></AdaptationSet></Period></MPD>",
        );
        assert!(read_mpd(unfragmented).is_none());

        // Storyboards (image/jpeg).
        let storyboard = PLAIN_MPD.replace(
            "</Period>",
            "  <AdaptationSet mimeType=\"image/jpeg\"><Representation id=\"sb\" bandwidth=\"1000\"><SegmentTemplate media=\"sb-$Number$.jpg\" duration=\"4\"/></Representation></AdaptationSet></Period>",
        );
        assert!(read_mpd(&storyboard).is_none());

        // Security / XML restrictions: DOCTYPE, ENTITY, non-UTF-8 encoding, unknown entity,
        // UTF-8 BOM, malformed XML.
        assert!(read_mpd(&format!("<!DOCTYPE MPD>{PLAIN_MPD}")).is_none());
        assert!(read_mpd(&format!("<!ENTITY x \"y\">{PLAIN_MPD}")).is_none());
        assert!(
            read_mpd(&PLAIN_MPD.replace("encoding=\"utf-8\"", "encoding=\"ISO-8859-1\"")).is_none()
        );
        assert!(read_mpd(&PLAIN_MPD.replace("id=\"v720\"", "id=\"v&unknown;\"")).is_none());
        assert!(read_mpd(&format!("\u{feff}{PLAIN_MPD}")).is_none());
        assert!(read_mpd("<MPD><Period></MPD>").is_none());
        assert!(read_mpd("<html><title>x</title></html>").is_none());
    }

    #[test]
    fn crafted_xml_costs_no_square() {
        assert!(
            parse_xml(&format!(
                "<MPD a=\"{}\"/>",
                "x".repeat(MAX_ATTRIBUTE_LINE + 1)
            ))
            .is_none()
        );
        let crafted = |n: usize| {
            [
                format!("<MPD><!-- {} --></MPD>", "- ".repeat(n)),
                format!("<MPD attr=\"{}\"/>", "a".repeat(n)),
                format!("<MPD>{}</MPD>", " ".repeat(n)),
            ]
        };
        let small = (MAX_ATTRIBUTE_LINE - 64) / mdm_labserver::growth::SCALE;
        mdm_labserver::growth::assert_linear(small, crafted, |docs| {
            let url = Url::parse("https://cdn.test/v/stream.mpd").unwrap();
            for _ in 0..20 {
                for d in &docs {
                    std::hint::black_box(Dash::parse(d, &url));
                }
            }
        });
    }

    #[test]
    fn nothing_makes_dash_panic() {
        let bits = [
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
            "<!DOCTYPE",
            "<!--",
            "-->",
            "<![CDATA[",
            "]]>",
            "<MPD",
            "</MPD>",
            "<Period",
            "</Period>",
            "<AdaptationSet",
            "</AdaptationSet>",
            "<Representation",
            "</Representation>",
            "<SegmentTemplate",
            "<SegmentList",
            "<SegmentURL",
            "<BaseURL",
            "</BaseURL>",
            "<ContentProtection",
            "/>",
            ">",
            "xmlns=\"urn:mpeg:dash:schema:mpd:2011\"",
            "xmlns:yt=\"http://youtube.com/yt/2012/10/10\"",
            "type=\"static\"",
            "type=\"dynamic\"",
            "mimeType=\"video/mp4\"",
            "mimeType=\"audio/mp4\"",
            "mimeType=\"text/vtt\"",
            "codecs=\"avc1.4d401f\"",
            "codecs=\"mp4a.40.2\"",
            "width=\"1280\"",
            "height=\"720\"",
            "frameRate=\"30\"",
            "bandwidth=\"1000000\"",
            "id=\"v1\"",
            "lang=\"en\"",
            "media=\"s-$Number$.m4s\"",
            "yt:contentLength=\"123\"",
            "&amp;",
            "&bad;",
            "&#x41;",
            "\"",
            "'",
            "=",
            " ",
            "\n",
            ":",
        ];
        let url = Url::parse("https://cdn.test/v/stream.mpd").unwrap();
        let mut seed: u64 = 0x517C_C1B7_2722_0A95;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..20_000 {
            let n = (next() % 45) as usize;
            let mut text = String::new();
            for _ in 0..n {
                text.push_str(bits[(next() % bits.len() as u64) as usize]);
            }
            let bytes: Vec<u8> = (0..(next() % 80)).map(|_| next() as u8).collect();
            for t in [text, String::from_utf8_lossy(&bytes).into_owned()] {
                let _ = Dash::parse(&t, &url);
                let _ = parse_xml(&t);
                let _ = unescape_xml(&t);
            }
        }
    }
}

"""The phone's design tokens for Android's own views (the browser's chrome, the launch screen):
android/app/src/main/res/values{,-night}/mdm_tokens.xml, worked out as crates/app/src/phonekit.rs
`tones()` works them out from palette.rs's phone colours (the default theme's), with the same
OKLab mix (derive.rs). Run after changing either:  python -I tools/android/phone-tokens.py
"""
import pathlib

ROOT = pathlib.Path(__file__).resolve().parents[2]

# palette.rs: (dark, light) of the phone roles tones() reads, and the Classic theme's accent (the
# seed of the phone's primary colours: another theme gives its own, at run time).
PALETTE = {
    "surface": ((0x0C, 0x1A, 0x33), (0xFF, 0xFF, 0xFF)),
    "window": ((0x08, 0x12, 0x26), (0xF0, 0xF0, 0xF0)),
    "text": ((0xF2, 0xF5, 0xFB), (0x1A, 0x1A, 0x1A)),
    "muted": ((0xB7, 0xC3, 0xDA), (0x5F, 0x5F, 0x5F)),
    "line": ((0x2A, 0x3D, 0x63), (0xDC, 0xDC, 0xDC)),
    "switch_off": ((0xB7, 0xC3, 0xDA), (0x86, 0x86, 0x86)),
    "accent": ((0x60, 0xCD, 0xFF), (0x00, 0x78, 0xD4)),
    "accent_text": ((0x60, 0xCD, 0xFF), (0x00, 0x67, 0xC0)),
    "on_accent": ((0x00, 0x00, 0x00), (0xFF, 0xFF, 0xFF)),
    "error": ((0xFF, 0x99, 0x99), (0xC4, 0x2B, 0x1C)),
    "go": ((0x57, 0xCC, 0x5A), (0x57, 0xCC, 0x5A)),
    "go_ink": ((0x08, 0x20, 0x0B), (0x08, 0x20, 0x0B)),
}


def lin(c):
    c /= 255
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def srgb(l):
    l = min(max(l, 0.0), 1.0)
    c = l * 12.92 if l <= 0.0031308 else 1.055 * l ** (1 / 2.4) - 0.055
    return int(min(max(round(c * 255), 0), 255))


def lab(rgb):
    r, g, b = (lin(v) for v in rgb)
    l = 0.41222146 * r + 0.53633255 * g + 0.051445995 * b
    m = 0.2119035 * r + 0.6806995 * g + 0.10739696 * b
    s = 0.08830246 * r + 0.28171885 * g + 0.6299787 * b
    l, m, s = (x ** (1 / 3) for x in (l, m, s))
    return (
        0.21045426 * l + 0.7936178 * m - 0.004072047 * s,
        1.9779985 * l - 2.4285922 * m + 0.4505937 * s,
        0.025904037 * l + 0.78277177 * m - 0.80867577 * s,
    )


def rgb(L):
    L_, a, b = L
    l = (L_ + 0.39633778 * a + 0.21580376 * b) ** 3
    m = (L_ - 0.105561346 * a - 0.06385417 * b) ** 3
    s = (L_ - 0.08948418 * a - 1.2914855 * b) ** 3
    return (
        srgb(4.0767417 * l - 3.3077116 * m + 0.23096994 * s),
        srgb(-1.268438 * l + 2.6097574 * m - 0.34131938 * s),
        srgb(-0.0042960863 * l - 0.7034186 * m + 1.7076147 * s),
    )


def mix(a, b, t):
    x, y = lab(a), lab(b)
    return rgb(tuple(p + (q - p) * t for p, q in zip(x, y)))


def tones(dark):
    p = {k: v[0 if dark else 1] for k, v in PALETTE.items()}
    s = p["surface"]
    return {
        "surface": s,
        "container": mix(s, p["text"], 0.08 if dark else 0.04),
        "container_high": mix(s, p["text"], 0.16 if dark else 0.10),
        "on_surface": p["text"],
        "on_surface_variant": p["muted"],
        "outline": p["switch_off"],
        "outline_variant": p["line"],
        "primary": p["accent"],
        "on_primary": p["on_accent"],
        # The accent's text: lighter in dark; on a light page the accent itself when it is dark
        # enough (Classic's), as phonekit.rs works it out.
        "primary_text": mix(p["accent"], (255, 255, 255), 0.15) if dark else p["accent"],
        "secondary_container": mix(s, p["accent"], 0.30 if dark else 0.16),
        "error": p["error"],
        "go": p["go"],
        "on_go": p["go_ink"],
    }


# phonekit.rs `dp` and `Type`: sizes in dp and sp.
DIMENS = {
    "touch": 48, "margin": 16, "row_one": 56, "row_two": 72, "app_bar": 64, "nav": 80,
    "icon": 24, "switch_w": 52, "switch_h": 32, "corner_sheet": 28, "corner_card": 16,
    "corner_chip": 8, "button_h": 40, "snackbar": 48,
}
TYPE = {
    "headline_small": 24, "title_large": 22, "title_medium": 16, "title_small": 14,
    "body_large": 16, "body_medium": 14, "body_small": 12, "label_large": 14,
    "label_medium": 12, "label_small": 11,
}


def write(dark):
    t = tones(dark)
    lines = [
        '<?xml version="1.0" encoding="utf-8"?>',
        "<!-- Written by tools/android/phone-tokens.py from phonekit.rs and palette.rs: the phone's",
        "     design tokens for Android's own views. Don't edit by hand. -->",
        "<resources>",
    ]
    lines += [f'    <color name="mdm_{k}">#{r:02X}{g:02X}{b:02X}</color>' for k, (r, g, b) in t.items()]
    if not dark:
        lines += [f'    <dimen name="mdm_{k}">{v}dp</dimen>' for k, v in DIMENS.items()]
        lines += [f'    <dimen name="mdm_type_{k}">{v}sp</dimen>' for k, v in TYPE.items()]
    lines.append("</resources>")
    folder = "values-night" if dark else "values"
    out = ROOT / "android/app/src/main/res" / folder / "mdm_tokens.xml"
    out.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(out)


write(False)
write(True)

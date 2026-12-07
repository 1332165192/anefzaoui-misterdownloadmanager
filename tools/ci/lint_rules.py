#!/usr/bin/env python3
"""Review catches that kept coming back, checked by script instead of by a reviewer.

    python3 tools/ci/lint_rules.py [--base <commit>] [--only <rule>,...] [--list]

Every rule below was asked for in review more than once, or is a cheap tripwire for a mistake
that cost real time. The whole-tree rules read every tracked file (`git ls-files`); with `--base`
the diff rules also read the lines the change adds compared with that commit (CI: a pull
request's base). It exits 1 when a rule found something, and says for each finding what it
found, where, why the rule exists and how to fix it or mark an exception.

Exceptions, each with its reason:
  * on the line, or the line above it, a comment `<rule>-ok: <reason>` (`sleep-ok: ...`);
  * a line in tools/ci/lint_allowlist.txt: `<rule> | <path glob> | <text on the line> | <reason>`
    (an empty text covers the whole file). An entry that matches nothing fails too, so the list
    stays short and true.

The pull request's description (Verified / Not verified lines, ROADMAP.md, CHANGELOG.md) is
checked by tools/ci/pr_body.py; new rows of the translation catalogs that only copy the English
by tools/i18n/reviewed_guard.py. Standard library only. Tests: tools/ci/tests/test_lint_rules.py.
"""

from __future__ import annotations

import argparse
import fnmatch
import os
import re
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Iterable, Iterator

ROOT = Path(__file__).resolve().parents[2]
ALLOWLIST = "tools/ci/lint_allowlist.txt"
# The checker and its tests quote the very patterns they look for.
SELF = {"tools/ci/lint_rules.py", "tools/ci/tests/test_lint_rules.py"}
MAX_BYTES = 4 << 20


@dataclass(frozen=True)
class Finding:
    rule: str
    path: str
    line: int  # 1-based; 0: the whole file
    what: str
    text: str = ""  # what an allowlist entry's text is looked for in (the line, a name)


@dataclass
class Tree:
    """The files a run reads: the checkout's tracked files, or a dict (the tests)."""

    files: dict[str, str] | None = None
    root: Path = ROOT
    # Lines the change adds, per file (1-based), when run with a base; None: whole-tree only.
    added: dict[str, set[int]] | None = None
    _paths: list[str] | None = field(default=None, repr=False)
    _cache: dict[str, str | None] = field(default_factory=dict, repr=False)

    def paths(self) -> list[str]:
        if self._paths is None:
            if self.files is not None:
                self._paths = sorted(self.files)
            else:
                out = git("ls-files", "-z", cwd=self.root)
                self._paths = sorted(p for p in out.split("\0") if p)
        return [p for p in self._paths if p not in SELF]

    def text(self, path: str) -> str | None:
        """The file's text; None for a binary, oversized, missing or non-UTF-8 file."""
        if self.files is not None:
            return self.files.get(path)
        if path not in self._cache:
            p = self.root / path
            try:
                if p.is_symlink() or p.stat().st_size > MAX_BYTES:
                    self._cache[path] = None
                else:
                    self._cache[path] = p.read_bytes().decode("utf-8")
            except (OSError, UnicodeDecodeError):
                self._cache[path] = None
        return self._cache[path]

    def lines(self, path: str) -> list[str]:
        t = self.text(path)
        return t.splitlines() if t is not None else []


def git(*args: str, cwd: Path = ROOT) -> str:
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True,
                          encoding="utf-8", errors="replace", check=True).stdout


def glob(path: str, pattern: str) -> bool:
    """`**` any folders, `*` within one name."""
    rx = re.escape(pattern).replace(r"\*\*/", "(?:.*/)?").replace(r"\*\*", ".*")
    rx = rx.replace(r"\*", "[^/]*").replace(r"\?", "[^/]")
    return re.fullmatch(rx, path) is not None


def marked(lines: list[str], n: int, rule: str) -> bool:
    """`<rule>-ok: <reason>` on line n (1-based) or the line above it."""
    rx = re.compile(rf"\b{re.escape(rule)}-ok:\s*\S")
    return any(0 < i <= len(lines) and rx.search(lines[i - 1]) for i in (n, n - 1))


def code_part(line: str, comment: str = "//") -> str:
    """A line without its trailing comment (good enough for the patterns here)."""
    i = line.find(comment)
    return line if i < 0 else line[:i]


# ---- #5 fixed sleeps in new test code (diff) --------------------------------------------------

TEST_PATH = re.compile(
    r"(?:^|/)tests?/|(?:^|/)tests\.rs$|_tests?\.rs$|(?:^|/)test_[^/]*\.py$|_test\.py$"
    r"|\.test\.[cm]?js$|^tools/extension/(?:e2e|test)\.mjs$")
SLEEP = re.compile(
    r"\b(?:thread|time)::sleep\s*\("  # Rust: std::thread::sleep, tokio::time::sleep
    r"|(?<![\w.:])sleep\s*\(\s*(?:std::time::|tokio::time::)?Duration::"  # an imported sleep
    r"|\btime\.sleep\s*\(|(?<![\w.])sleep\s*\(\s*\d"  # Python
    r"|\bsetTimeout\s*\(\s*\w+\s*,\s*\d|\bawait\s+(?:sleep|delay|wait)\s*\(\s*\d"  # JavaScript
    r"|\bStart-Sleep\b|^\s*sleep\s+\d")  # PowerShell, shell
TEST_MOD = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{")


def rust_test_start(lines: list[str]) -> int | None:
    """The first line (1-based) of a `#[cfg(test)] mod … {` block: test code from there on."""
    for i, line in enumerate(lines):
        if line.strip() == "#[cfg(test)]":
            for j in range(i + 1, min(i + 4, len(lines))):
                if TEST_MOD.match(lines[j]):
                    return j + 1
                if not lines[j].strip().startswith("#["):
                    break
    return None


def check_sleep(tree: Tree) -> Iterator[Finding]:
    for path, added in sorted((tree.added or {}).items()):
        if path in SELF:
            continue
        lines = tree.lines(path)
        start = None
        if not TEST_PATH.search(path):
            if not (path.endswith(".rs") and "/src/" in path):
                continue
            start = rust_test_start(lines)
            if start is None:
                continue
        for n in sorted(added):
            if start is not None and n < start or n > len(lines):
                continue
            line = lines[n - 1]
            if SLEEP.search(code_part(line, "#" if path.endswith((".py", ".sh", ".ps1")) else "//")):
                yield Finding("sleep", path, n, "a fixed sleep added to test code", line)


# ---- #6 Windows calls in win32.rs, Linux/macOS calls in unix.rs ------------------------------

WINDOWS_API = re.compile(r"(?<![\w:])(?:windows_sys|winapi|windows)::")
LIBC = re.compile(r"(?<![\w:])libc::")


def owned_by(path: str, name: str) -> bool:
    return path.endswith("/" + name + ".rs") or f"/{name}/" in path


def check_platform_calls(tree: Tree) -> Iterator[Finding]:
    for path in tree.paths():
        if not (path.startswith("crates/app/src/") and path.endswith(".rs")):
            continue
        for n, line in enumerate(tree.lines(path), 1):
            code = code_part(line)
            if WINDOWS_API.search(code) and not owned_by(path, "win32"):
                yield Finding("platform-calls", path, n,
                              "a Windows API call outside crates/app/src/win32.rs", line)
            if LIBC.search(code) and not owned_by(path, "unix"):
                yield Finding("platform-calls", path, n,
                              "a libc call outside crates/app/src/unix.rs", line)


# ---- #7 #[allow(unsafe_code)] only where unsafe code is owned --------------------------------

ALLOW_UNSAFE = re.compile(r"(?:allow|expect)\s*\([^)]*\bunsafe_code\b")


def check_unsafe_code(tree: Tree) -> Iterator[Finding]:
    for path in tree.paths():
        if not path.endswith(".rs") or owned_by(path, "win32") or owned_by(path, "unix"):
            continue
        for n, line in enumerate(tree.lines(path), 1):
            if ALLOW_UNSAFE.search(code_part(line)):
                yield Finding("unsafe-code", path, n,
                              "unsafe code allowed outside the files that own it", line)


# ---- #8 test servers listen on 127.0.0.1 ------------------------------------------------------

LOOPBACK_SCOPE = re.compile(
    r"^crates/[^/]+/(?:tests|examples|benches)/|^crates/labserver/|^tools/|^services/[^/]+/test/")
SCRIPT_EXT = (".rs", ".py", ".mjs", ".js", ".cjs", ".ps1", ".psm1", ".sh")
LISTENS = re.compile(r"bind|listen|Listener|HTTPServer|TCPServer|UDPServer|http\.server"
                     r"|createServer|Prefixes\.Add|--host\b", re.I)
ANY_ADDRESS = re.compile(
    r"0\.0\.0\.0|\[::\]|[\"']::[\"']|UNSPECIFIED|IPAddress\]::(?:Any|IPv6Any)|IPv6Any"
    r"|https?://[+*]:|\blocalhost\b|\[\s*0\s*,\s*0\s*,\s*0\s*,\s*0\s*\]|\(\s*([\"'])\1\s*,")
# Node: `.listen(port)` or `.listen(port, callback)` listens on every address.
NODE_PORT_ONLY = re.compile(r"\.listen\(\s*[\w.]+\s*(?:\)|,\s*(?:\(|async\b|function\b|\w+\s*=>))")
PY_HTTP_SERVER = re.compile(r"-m\s+http\.server\b")


def check_loopback(tree: Tree) -> Iterator[Finding]:
    for path in tree.paths():
        if not (LOOPBACK_SCOPE.search(path) and path.endswith(SCRIPT_EXT)):
            continue
        hash_comments = path.endswith((".py", ".sh", ".ps1", ".psm1"))
        for n, line in enumerate(tree.lines(path), 1):
            code = code_part(line, "#" if hash_comments else "//")
            bad = (LISTENS.search(code) and ANY_ADDRESS.search(code)) \
                or (path.endswith((".mjs", ".js", ".cjs")) and NODE_PORT_ONLY.search(code)) \
                or (PY_HTTP_SERVER.search(code) and not re.search(r"(?:-b|--bind)\s+127\.0\.0\.1", code))
            if bad:
                yield Finding("loopback", path, n,
                              "a test or tool server that may listen beyond 127.0.0.1", line)


# ---- #9 a started MDM has its own data folder ------------------------------------------------

LAUNCH = re.compile(
    r"CARGO_BIN_EXE_misterdownloadmanager(?:-cli)?\b(?!-)"
    r"|cargo\s+run\b[^\n]*?-p\s+mdm-(?:app|cli)\b"
    r"|[\\/](?:debug|release)[\\/]misterdownloadmanager(?:-cli)?(?:\.exe)?\b(?!-)"
    r"|MacOS[\\/]misterdownloadmanager(?:-cli)?\b(?!-)")
DATA_DIR = re.compile(r"MDM_DATA_DIR|--data\b")
LAUNCH_EXT = (".rs", ".py", ".mjs", ".js", ".cjs", ".ps1", ".psm1", ".sh")


def check_data_dir(tree: Tree) -> Iterator[Finding]:
    for path in tree.paths():
        if not path.endswith(LAUNCH_EXT) or re.match(r"crates/[^/]+/src/", path):
            continue
        text = tree.text(path)
        if not text or DATA_DIR.search(text):
            continue
        for n, line in enumerate(text.splitlines(), 1):
            if LAUNCH.search(line):
                yield Finding("data-dir", path, n,
                              "starts MDM, and the file never sets MDM_DATA_DIR (or --data)", line)
                break


# ---- #11 deletes by rooted path, no wildcards ---------------------------------------------------

PS_REMOVE = re.compile(r"(?i)(?<![\w-])Remove-Item\b(.*)")
PS_TOKEN = re.compile(r'"[^"]*"|\'[^\']*\'|\([^()]*(?:\([^()]*\)[^()]*)*\)|[^\s,;|}]+')
PS_VALUE_PARAMS = {"-erroraction", "-ea", "-include", "-exclude", "-filter", "-credential",
                   "-stream", "-warningaction", "-informationaction"}
SH_REMOVE = re.compile(
    r"(?:^|[;&|({]|\bthen\b|\bdo\b|\belse\b|\bsudo\b|\bshell\b|-exec\b)\s*(rm|rmdir|unlink)\s+(.*)")
SH_FIND_DELETE = re.compile(r"(?:^|[;&|({])\s*find\s+(\S+).*\s-delete\b")
SH_END = re.compile(r"\s(?:;|&&|\|\||\||\d?>)|[;)}]|$")


def mask_quotes(line: str) -> str:
    """The line with what is inside quotes blanked, same length."""
    return re.sub(r'"[^"]*"|\'[^\']*\'',
                  lambda m: m.group(0)[0] + "_" * (len(m.group(0)) - 2) + m.group(0)[-1], line)


def ps_rooted(arg: str) -> bool:
    a = arg.strip("\"'")
    return bool(re.match(r"(?i)\$|\(|env:|[a-z]:[\\/]|\\\\", a)) or arg.startswith("(")


def sh_rooted(arg: str) -> bool:
    return bool(re.match(r"[\"']?[$/~]", arg))


def check_delete_path(tree: Tree) -> Iterator[Finding]:
    for path in tree.paths():
        is_ps = path.endswith((".ps1", ".psm1"))
        is_sh = path.endswith((".sh", ".bash"))
        if not (is_ps or is_sh):
            continue
        for n, line in enumerate(tree.lines(path), 1):
            if line.lstrip().startswith("#"):
                continue
            problems = []
            if is_ps:
                for m in PS_REMOVE.finditer(line):
                    rest = re.split(r"[;|}]", m.group(1), maxsplit=1)[0]
                    toks, skip = PS_TOKEN.findall(rest), False
                    for t in toks:
                        if skip:
                            skip = False
                            continue
                        low = t.lower()
                        if low in PS_VALUE_PARAMS:
                            skip = True
                            continue
                        if t.startswith("-"):
                            continue
                        if low.strip("\"'").startswith("env:"):
                            continue
                        if not ps_rooted(t):
                            problems.append(f"Remove-Item of a relative path ({t})")
                        elif re.search(r"[*?]", t) and not t.startswith("("):
                            problems.append(f"Remove-Item with a wildcard ({t})")
            else:
                # Commands are found with quoted text blanked out (`echo "then rm it"` runs no
                # rm); their arguments are read from the line itself.
                masked = mask_quotes(line)
                cut = masked.find(" #")
                masked, code = (masked, line) if cut < 0 else (masked[:cut], line[:cut])
                for m in SH_REMOVE.finditer(masked):
                    end = SH_END.search(masked.replace("{}", "__"), m.start(2)).start()
                    args = code[m.start(2):end].replace("{}", "\u2400")
                    for t in re.findall(r'"[^"]*"\S*|\'[^\']*\'\S*|\S+', args):
                        if t.startswith("-") or t in ("\u2400", "+", "\\;"):
                            continue
                        if not sh_rooted(t):
                            problems.append(f"{m.group(1)} of a relative path ({t})")
                        elif re.search(r"[*?]", t.replace('"$', "").replace("${", "")):
                            problems.append(f"{m.group(1)} with a wildcard ({t})")
                for m in SH_FIND_DELETE.finditer(masked):
                    start = code[m.start(1):].split()[0]
                    if not sh_rooted(start):
                        problems.append(f"find -delete under a relative path ({start})")
            for p in problems:
                yield Finding("delete-path", path, n, p, line)


# ---- #12 PowerShell functions aren't named after a built-in alias ----------------------------

# Windows PowerShell 5.1's aliases (`Get-Alias` without a profile), with PowerShell 7's gcb, scb.
PS_ALIASES = set("""
% ? ac asnp cat cd cfs chdir clc clear clhy cli clp cls clv cnsn compare copy cp cpi cpp curl
cvpa dbp del diff dir dnsn ebp echo epal epcsv epsn erase etsn exsn fc fhx fl foreach ft fw gal
gbp gc gcb gci gcm gcs gdr ghy gi gjb gl gm gmo gp gps gpv group gsn gsnp gsv gu gv gwmi h
history icm iex ihy ii ipal ipcsv ipmo ipsn irm ise iwmi iwr kill lp ls man md measure mi mount
move mp mv nal ndr ni nmo npssc nsn nv ogv oh popd ps pushd pwd r rbp rcjb rcsn rd rdr ren ri
rjb rm rmdir rmo rni rnp rp rsn rsnp rujb rv rvpa rwmi sajb sal saps sasv sbp sc scb select set
shcm si sl sleep sls sort sp spjb spps spsv start sujb sv swmi tee trcm type wget where wjb
write
""".split())
PS_FUNCTION = re.compile(r"(?i)^\s*(?:function|filter)\s+(?:(?:global|script|local|private):)?([\w-]+)")


def check_ps_alias(tree: Tree) -> Iterator[Finding]:
    for path in tree.paths():
        if not path.endswith((".ps1", ".psm1")):
            continue
        for n, line in enumerate(tree.lines(path), 1):
            m = PS_FUNCTION.match(line)
            if m and m.group(1).lower() in PS_ALIASES:
                yield Finding("ps-alias", path, n,
                              f"function `{m.group(1)}` has a built-in alias's name", line)


# ---- #13 no secret-shaped strings -------------------------------------------------------------

SECRETS = [
    ("a GitHub token", re.compile(r"\bgh[pousr]_[A-Za-z0-9]{36,}")),
    ("a GitHub token", re.compile(r"\bgithub_pat_[A-Za-z0-9_]{40,}")),
    ("an AWS access key", re.compile(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b")),
    ("a private key", re.compile(r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----")),
    ("an API key", re.compile(r"\bsk-[A-Za-z0-9_-]{32,}")),
    ("a Slack token", re.compile(r"\bxox[abposr]-[A-Za-z0-9-]{10,}")),
    ("a Google API key", re.compile(r"\bAIza[0-9A-Za-z_-]{35}")),
    ("a payment key", re.compile(r"\b[rs]k_live_[0-9A-Za-z]{20,}")),
    ("an npm token", re.compile(r"\bnpm_[A-Za-z0-9]{36}\b")),
    ("a GitLab token", re.compile(r"\bglpat-[A-Za-z0-9_-]{20,}")),
    ("a webhook address", re.compile(r"hooks\.slack\.com/services/T[A-Z0-9]+/")),
]


def check_secret(tree: Tree) -> Iterator[Finding]:
    for path in tree.paths():
        for n, line in enumerate(tree.lines(path), 1):
            for what, rx in SECRETS:
                if rx.search(line):
                    yield Finding("secret", path, n, f"looks like {what}", line)
                    break


# ---- #14 Android components exported only when listed -----------------------------------------

COMPONENT = re.compile(r"<(activity|activity-alias|service|receiver|provider)\b([^>]*)>", re.S)
ATTR = re.compile(r'android:(name|exported)\s*=\s*"([^"]*)"')


def check_android_exported(tree: Tree) -> Iterator[Finding]:
    for path in tree.paths():
        if not path.endswith("AndroidManifest.xml"):
            continue
        text = tree.text(path) or ""
        for m in COMPONENT.finditer(text):
            attrs = dict(ATTR.findall(m.group(2)))
            name = attrs.get("name", "?")
            n = text.count("\n", 0, m.start()) + 1
            if "exported" not in attrs:
                yield Finding("android-exported", path, n,
                              f"{m.group(1)} {name} doesn't say android:exported", name)
            elif attrs["exported"] == "true":
                yield Finding("android-exported", path, n,
                              f"{m.group(1)} {name} is exported to every app", name)


# ---- #18 merge-conflict markers -----------------------------------------------------------------

CONFLICT = re.compile(r"^(?:<{7}|>{7}|\|{7})(?: |$)")


def check_conflict_marker(tree: Tree) -> Iterator[Finding]:
    for path in tree.paths():
        lines = tree.lines(path)
        hits = [n for n, line in enumerate(lines, 1) if CONFLICT.match(line)]
        if hits:
            hits += [n for n, line in enumerate(lines, 1) if line == "=" * 7]
        for n in sorted(hits):
            yield Finding("conflict-marker", path, n, "a merge-conflict marker", lines[n - 1])


# ---- the rules --------------------------------------------------------------------------------


@dataclass(frozen=True)
class Rule:
    id: str
    check: Callable[[Tree], Iterable[Finding]]
    why: str
    fix: str
    diff: bool = False


RULES = [
    Rule("sleep", check_sleep,
         "a test that waits a fixed time passes by luck and fails on a slow CI runner.",
         "wait for the condition itself (poll with a deadline, a channel, the process's exit); "
         "a pause between polls, or one that is the point of the test, is marked.",
         diff=True),
    Rule("platform-calls", check_platform_calls,
         "the app's Windows calls live in crates/app/src/win32.rs and its Linux and macOS calls "
         "in unix.rs, so the rest stays portable and the platform code is reviewed in one place.",
         "move the call behind a function in win32.rs or unix.rs and call that."),
    Rule("unsafe-code", check_unsafe_code,
         "the workspace denies unsafe code; only win32.rs, unix.rs and the few files listed in "
         "tools/ci/lint_allowlist.txt own it, so every unsafe block is in a known place.",
         "put the call in win32.rs or unix.rs; a new file that must own unsafe code is listed."),
    Rule("loopback", check_loopback,
         "a test or tool listening beyond 127.0.0.1 raises a firewall prompt over someone's work "
         "and exposes a test server to the network; `localhost` also reaches other programs' "
         "browser hooks.",
         "listen on 127.0.0.1 (Rust `127.0.0.1:0`, Node `.listen(port, \"127.0.0.1\")`, Python "
         "`(\"127.0.0.1\", port)`); an address that is only a value under test is marked."),
    Rule("data-dir", check_data_dir,
         "an MDM started without its own data folder reads and rewrites the real user's settings "
         "and download list.",
         "set MDM_DATA_DIR to a folder of the script's or test's own (or pass --data <folder>); "
         "a file that only names the program, or starts something else, is marked."),
    Rule("delete-path", check_delete_path,
         "a delete with a relative path or a wildcard removes whatever the current folder holds "
         "when a script runs from somewhere else.",
         "delete by a path rooted in a variable or an absolute path, without wildcards "
         "(`find \"$dir\" -maxdepth 1 -type f -delete`, `Get-ChildItem $dir | Remove-Item`)."),
    Rule("ps-alias", check_ps_alias,
         "a built-in alias wins over a function of the same name, so calling the helper runs "
         "the alias's command instead (`cli` is Clear-Item).",
         "give the function a Verb-Noun name."),
    Rule("secret", check_secret,
         "a key or token in the repository is public the moment it is pushed.",
         "remove it, revoke it, and read it from the environment or a git-ignored file; a "
         "made-up test value is marked."),
    Rule("android-exported", check_android_exported,
         "an exported Android component can be started by any app on the phone.",
         "set android:exported=\"false\"; a component that must be reachable from outside is "
         "listed."),
    Rule("conflict-marker", check_conflict_marker,
         "a merge-conflict marker left in a file breaks it, silently in Markdown and catalogs.",
         "resolve the conflict (only CHANGELOG.md and ROADMAP.md keep both sides)."),
]
BY_ID = {r.id: r for r in RULES}


# ---- exceptions -------------------------------------------------------------------------------


@dataclass(frozen=True)
class Allow:
    rule: str
    path: str
    text: str
    reason: str
    line: int


def read_allowlist(text: str) -> tuple[list[Allow], list[str]]:
    entries, errors = [], []
    for n, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = [p.strip() for p in line.split("|", 3)]
        if len(parts) != 4 or not parts[3]:
            errors.append(f"{ALLOWLIST}:{n}: needs `<rule> | <path glob> | <text> | <reason>`")
            continue
        entries.append(Allow(parts[0], parts[1], parts[2], parts[3], n))
    return entries, errors


def allowed(f: Finding, entries: list[Allow]) -> Allow | None:
    for a in entries:
        if a.rule == f.rule and glob(f.path, a.path) and (not a.text or a.text in f.text):
            return a
    return None


def run(tree: Tree, rules: list[Rule], allow_text: str) -> tuple[list[Finding], list[str]]:
    """The findings left after the exceptions, and the allowlist's own errors."""
    entries, errors = read_allowlist(allow_text)
    ids = {r.id for r in rules}
    used: set[int] = set()
    left = []
    for rule in rules:
        if rule.diff and tree.added is None:
            continue
        for f in rule.check(tree):
            if f.line and marked(tree.lines(f.path), f.line, f.rule):
                continue
            a = allowed(f, entries)
            if a:
                used.add(a.line)
                continue
            left.append(f)
    for a in entries:
        if a.rule in ids and a.line not in used and not BY_ID[a.rule].diff:
            errors.append(f"{ALLOWLIST}:{a.line}: `{a.rule} | {a.path} | {a.text}` matches "
                          "nothing any more: remove it")
        elif a.rule not in BY_ID and a.rule != "english-row":
            errors.append(f"{ALLOWLIST}:{a.line}: no rule named `{a.rule}`")
    return left, errors


# ---- the diff ---------------------------------------------------------------------------------

HUNK = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")


def added_lines(diff: str) -> dict[str, set[int]]:
    out: dict[str, set[int]] = {}
    cur = None
    for line in diff.splitlines():
        if line.startswith("+++ "):
            name = line[4:]
            cur = None if name == "/dev/null" else name[2:] if name[:2] == "b/" else name
        elif line.startswith("@@") and cur is not None:
            m = HUNK.match(line)
            if m:
                start, count = int(m.group(1)), int(m.group(2) or "1")
                out.setdefault(cur, set()).update(range(start, start + count))
    return out


def diff_against(base: str, root: Path = ROOT) -> dict[str, set[int]]:
    try:
        mb = git("merge-base", base, "HEAD", cwd=root).strip()
    except subprocess.CalledProcessError:
        mb = base  # a shallow clone: the base itself (the merge commit's first parent)
    return added_lines(git("diff", "--no-color", "--no-renames", "--no-ext-diff", "-U0", mb,
                           cwd=root))


# ---- output -----------------------------------------------------------------------------------


def report(findings: list[Finding], errors: list[str], annotate: bool) -> str:
    out = []
    for f in findings:
        rule = BY_ID[f.rule]
        where = f"{f.path}:{f.line}" if f.line else f.path
        out.append(f"{where}: [{f.rule}] {f.what}")
        if f.text and f.line:
            out.append(f"    {f.text.strip()[:160]}")
        out.append(f"    why: {rule.why}")
        out.append(f"    fix: {rule.fix}")
        out.append(f"    exception (with its reason): `{f.rule}-ok: <reason>` in a comment on the "
                   f"line or the line above, or a line in {ALLOWLIST}")
        if annotate:
            msg = f"{f.what}. Why: {rule.why} Fix: {rule.fix}".replace("\n", " ")
            out.append(f"::error file={f.path},line={max(f.line, 1)},title=lint: {f.rule}::{msg}")
    for e in errors:
        out.append(e)
        if annotate:
            out.append(f"::error file={ALLOWLIST},title=lint allowlist::{e}")
    return "\n".join(out)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--base", help="also check the lines added since this commit")
    ap.add_argument("--only", help="comma-separated rule ids")
    ap.add_argument("--list", action="store_true", help="list the rules and exit")
    ap.add_argument("--root", default=str(ROOT), help=argparse.SUPPRESS)
    args = ap.parse_args(argv)
    if args.list:
        for r in RULES:
            print(f"{r.id}{' (diff)' if r.diff else ''}: {r.why}")
        return 0
    root = Path(args.root)
    rules = RULES
    if args.only:
        wanted = [w.strip() for w in args.only.split(",") if w.strip()]
        unknown = [w for w in wanted if w not in BY_ID]
        if unknown:
            ap.error(f"no rule named {', '.join(unknown)}")
        rules = [BY_ID[w] for w in wanted]
    tree = Tree(root=root)
    if args.base:
        tree.added = diff_against(args.base, root)
    allow_path = root / ALLOWLIST
    allow_text = allow_path.read_text(encoding="utf-8") if allow_path.exists() else ""
    findings, errors = run(tree, rules, allow_text)
    text = report(findings, errors, os.environ.get("GITHUB_ACTIONS") == "true")
    if text:
        print(text)
    ran = [r.id for r in rules if not r.diff or tree.added is not None]
    print(f"lint rules: {len(ran)} run ({', '.join(ran)}); {len(tree.paths())} files; "
          f"{len(findings)} finding(s), {len(errors)} allowlist error(s)")
    if args.base:
        new = [ln for ln in git("diff", "--no-color", "-U0", args.base, "--", ALLOWLIST, cwd=root)
               .splitlines() if ln.startswith("+") and not ln.startswith("+++")
               and ln[1:].strip() and not ln[1:].lstrip().startswith("#")]
        if new:
            print("exceptions this change adds to the allowlist (a reviewer checks each reason):")
            print("\n".join("  " + ln[1:] for ln in new))
    return 1 if findings or errors else 0


if __name__ == "__main__":
    sys.exit(main())

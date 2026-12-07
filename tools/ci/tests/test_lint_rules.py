"""tools/ci/lint_rules.py (and the english-row rule of tools/i18n/reviewed_guard.py): each rule
fires on a small violation, stays quiet on the accepted forms, and honours its exceptions; and
the repository itself passes every rule.
Run: python3 -m unittest discover -s tools/ci/tests -v
"""

from __future__ import annotations

import shutil
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools" / "ci"))
sys.path.insert(0, str(ROOT / "tools" / "i18n"))

import lint_rules as L  # noqa: E402
import reviewed_guard  # noqa: E402

# Made of parts, so this file holds no secret-shaped string or conflict marker of its own.
GH_TOKEN = "gh" + "p_" + "A1b2C3d4" * 5
KEY_HEAD = "-----BEGIN " + "RSA PRIVATE KEY-----"
OURS, THEIRS = "<" * 7 + " HEAD", ">" * 7 + " main"


def find(rule: str, files: dict[str, str], added: dict[str, set[int]] | None = None,
         allow: str = "") -> list[L.Finding]:
    tree = L.Tree(files=files, added=added)
    left, errors = L.run(tree, [L.BY_ID[rule]], allow)
    assert not errors, errors
    return left


class Sleep(unittest.TestCase):
    def test_added_sleep_in_a_test_fires(self):
        files = {"crates/engine/tests/x.rs": "fn t() {\n    std::thread::sleep(Duration::from_millis(50));\n}\n"}
        got = find("sleep", files, {"crates/engine/tests/x.rs": {2}})
        self.assertEqual([(f.path, f.line) for f in got], [("crates/engine/tests/x.rs", 2)])

    def test_the_forms(self):
        for line in ("tokio::time::sleep(Duration::from_secs(1)).await;",
                     "sleep(Duration::from_millis(10)).await;", "time.sleep(0.5)",
                     "await sleep(200);", "setTimeout(done, 100);", "Start-Sleep -Seconds 1"):
            with self.subTest(line=line):
                self.assertTrue(find("sleep", {"tools/x/tests/a.py": line}, {"tools/x/tests/a.py": {1}}))

    def test_only_added_lines_count(self):
        files = {"crates/engine/tests/x.rs": "std::thread::sleep(d);\nlet a = 1;\n"}
        self.assertEqual(find("sleep", files, {"crates/engine/tests/x.rs": {2}}), [])

    def test_not_run_without_a_base(self):
        files = {"crates/engine/tests/x.rs": "std::thread::sleep(d);\n"}
        self.assertEqual(find("sleep", files, None), [])

    def test_marker_on_the_line_or_above(self):
        for text in ("std::thread::sleep(d); // sleep-ok: the server's 1 s timeout is the test\n",
                     "// sleep-ok: a poll interval inside a deadline loop\nstd::thread::sleep(d);\n"):
            n = text.count("\n")
            self.assertEqual(find("sleep", {"crates/a/tests/x.rs": text}, {"crates/a/tests/x.rs": {n}}), [])

    def test_marker_needs_a_reason(self):
        text = "std::thread::sleep(d); // sleep-ok:\n"
        self.assertTrue(find("sleep", {"crates/a/tests/x.rs": text}, {"crates/a/tests/x.rs": {1}}))

    def test_src_only_inside_a_test_module(self):
        src = ("fn work() {\n    std::thread::sleep(d);\n}\n\n#[cfg(test)]\nmod tests {\n"
               "    fn t() { std::thread::sleep(d); }\n}\n")
        got = find("sleep", {"crates/app/src/a.rs": src}, {"crates/app/src/a.rs": {2, 7}})
        self.assertEqual([f.line for f in got], [7])

    def test_the_checkers_own_tests_are_skipped(self):
        path = "tools/ci/tests/test_lint_rules.py"
        self.assertEqual(find("sleep", {path: "time.sleep(1)"}, {path: {1}}), [])

    def test_non_test_files_ignored(self):
        self.assertEqual(find("sleep", {"tools/lab/x.ps1": "Start-Sleep 1"}, {"tools/lab/x.ps1": {1}}), [])


class PlatformCalls(unittest.TestCase):
    def test_fires_outside_the_owners(self):
        files = {"crates/app/src/a.rs": "let e = libc::ENOTSUP;\nwindows_sys::Win32::Foo();\n"}
        self.assertEqual(len(find("platform-calls", files)), 2)

    def test_owners_and_std_paths_pass(self):
        files = {"crates/app/src/unix.rs": "libc::getpid();",
                 "crates/app/src/win32.rs": "windows_sys::Win32::Foo();",
                 "crates/app/src/b.rs": "use std::os::windows::process::CommandExt; // libc:: in a comment",
                 "crates/engine/src/c.rs": "libc::getpid();"}
        self.assertEqual(find("platform-calls", files), [])


class UnsafeCode(unittest.TestCase):
    def test_fires_and_allowlist(self):
        files = {"crates/engine/src/x.rs": "#[allow(unsafe_code)]\nfn f() {}\n",
                 "crates/app/src/win32.rs": "#![allow(unsafe_code)]\n"}
        self.assertEqual([f.path for f in find("unsafe-code", files)], ["crates/engine/src/x.rs"])
        allow = "unsafe-code | crates/engine/src/x.rs | | owns one call\n"
        self.assertEqual(find("unsafe-code", files, allow=allow), [])


class Loopback(unittest.TestCase):
    def test_fires(self):
        for path, line in (("crates/a/tests/x.rs", 'TcpListener::bind("0.0.0.0:0")'),
                           ("crates/a/tests/x.rs", "TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))"),
                           ("tools/x/serve.py", 'ThreadingHTTPServer(("", port), H)'),
                           ("tools/x/serve.mjs", "server.listen(port);"),
                           ("tools/x/serve.mjs", "server.listen(0, () => {});"),
                           ("tools/x/serve.mjs", 'server.listen(8080, "localhost");'),
                           ("tools/x/serve.sh", "python3 -m http.server 8000"),
                           ("crates/labserver/src/x.rs", 'TcpListener::bind("[::]:80")')):
            with self.subTest(line=line):
                self.assertTrue(find("loopback", {path: line}))

    def test_loopback_and_out_of_scope_pass(self):
        files = {"crates/a/tests/x.rs": 'TcpListener::bind("127.0.0.1:0")',
                 "tools/x/serve.mjs": 'server.listen(0, "127.0.0.1", () => {});',
                 "tools/x/serve.sh": "python3 -m http.server -b 127.0.0.1 8000",
                 "tools/x/cookies.py": "jar.set('localhost', 'a')",
                 "crates/remote/src/server.rs": 'bind("0.0.0.0:80")'}
        self.assertEqual(find("loopback", files), [])


class DataDir(unittest.TestCase):
    def test_fires_without_a_data_folder(self):
        for path, text in (("crates/app/tests/x.rs", 'Command::new(env!("CARGO_BIN_EXE_misterdownloadmanager"))'),
                           ("tools/lab/x.ps1", "& $root\\target\\release\\misterdownloadmanager.exe /show options"),
                           ("tools/lab/x.sh", '"$APP/Contents/MacOS/misterdownloadmanager" &'),
                           ("tools/x.sh", "cargo run -p mdm-app -- --cli get $url")):
            with self.subTest(path=path):
                self.assertEqual(len(find("data-dir", {path: text})), 1)

    def test_passes_with_one_or_another_program(self):
        files = {"crates/app/tests/x.rs": 'Command::new(APP).env("MDM_DATA_DIR", d)\nconst APP: &str = env!("CARGO_BIN_EXE_misterdownloadmanager");',
                 "tools/x.sh": "cargo run -p mdm-app -- --cli --data \"$d\" get $url",
                 "tools/y.sh": '"$APP/Contents/MacOS/misterdownloadmanager-nmhost" --version',
                 "crates/nmhost/tests/x.rs": 'env!("CARGO_BIN_EXE_misterdownloadmanager-nmhost")'}
        self.assertEqual(find("data-dir", files), [])


class DeletePath(unittest.TestCase):
    def test_fires(self):
        for path, line in (("tools/x.sh", "rm -f $d/logs/*"), ("tools/x.sh", "rm -rf build"),
                           ("tools/x.sh", "cd /tmp && rm -rf out"), ("tools/x.sh", "find . -name '*.o' -delete"),
                           ("tools/x.ps1", "Remove-Item out -Recurse"),
                           ("tools/x.ps1", 'Remove-Item "$dir\\*.log"'),
                           ("tools/x.ps1", "Remove-Item -Path o*.bin -Force")):
            with self.subTest(line=line):
                self.assertTrue(find("delete-path", {path: line}))

    def test_rooted_forms_pass(self):
        files = {"tools/x.sh": '\n'.join([
            'rm -rf "$WORK"', "rm -f -- \"$full\"", "adb shell rm -rf /sdcard/Download/X",
            'find "$work" -mindepth 1 -exec rm -rf {} +', 'find "$d/logs" -maxdepth 1 -type f -delete',
            "rm -rf ~/lab/bin/$label", "# rm -rf build (a comment)", 'echo "then rm it"']),
            "tools/x.ps1": '\n'.join([
                "Remove-Item -LiteralPath $dir -Recurse -Force",
                'Remove-Item -LiteralPath (Join-Path $dir "_locales/si") -Recurse -Force',
                "Remove-Item Env:MDM_DATA_DIR, Env:MDM_ZOOM -ErrorAction SilentlyContinue",
                "Remove-Item $msg, $out -ErrorAction SilentlyContinue",
                "ForEach-Object { Remove-Item -Recurse -Force $_.FullName }",
                'Remove-Item "C:\\mdm-wt\\x" -Recurse'])}
        self.assertEqual(find("delete-path", files), [])


class PsAlias(unittest.TestCase):
    def test_fires_on_alias_names(self):
        text = "function cli { }\nfunction script:Rm($p) { }\nfunction Get-Thing { }\nfilter sc { }\n"
        self.assertEqual([f.line for f in find("ps-alias", {"tools/x.ps1": text})], [1, 2, 4])

    @unittest.skipUnless(shutil.which("powershell"), "Windows PowerShell's own alias list")
    def test_list_matches_windows_powershell(self):
        out = subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command",
                              "Get-Alias | ForEach-Object Name"], capture_output=True, text=True,
                             timeout=60).stdout.split()
        missing = sorted({a.lower() for a in out} - L.PS_ALIASES)
        self.assertEqual(missing, [], "add these to PS_ALIASES")


class Secret(unittest.TestCase):
    def test_fires(self):
        for line in (f"token = '{GH_TOKEN}'", KEY_HEAD, "AKIA" + "ABCDEFGHIJKLMNOP",
                     "key: sk-" + "x" * 40):
            with self.subTest(line=line[:12]):
                self.assertTrue(find("secret", {"tools/x.py": line}))

    def test_quiet_and_marked(self):
        files = {"a.json": '"integrity": "sha512-' + "A" * 80 + '"',
                 "b.py": f"FAKE = '{GH_TOKEN}'  # secret-ok: a made-up token for the parser's test"}
        self.assertEqual(find("secret", files), [])


class AndroidExported(unittest.TestCase):
    MANIFEST = """<manifest>
  <application>
    <activity
        android:name=".MainActivity"
        android:exported="true" />
    <service android:name=".Job" android:exported="false" />
    <receiver android:name=".Hook" />
    <provider android:name=".Files" android:exported="true" />
  </application>
</manifest>
"""

    def test_fires_and_allowlist(self):
        files = {"android/app/src/main/AndroidManifest.xml": self.MANIFEST}
        got = find("android-exported", files)
        self.assertEqual([f.text for f in got], [".MainActivity", ".Hook", ".Files"])
        allow = "android-exported | android/**/AndroidManifest.xml | .MainActivity | launcher\n"
        self.assertEqual([f.text for f in find("android-exported", files, allow=allow)], [".Hook", ".Files"])


class ConflictMarker(unittest.TestCase):
    def test_fires(self):
        text = f"a\n{OURS}\nb\n{'=' * 7}\nc\n{THEIRS}\n"
        self.assertEqual([f.line for f in find("conflict-marker", {"ROADMAP.md": text})], [2, 4, 6])

    def test_a_heading_underline_alone_passes(self):
        self.assertEqual(find("conflict-marker", {"a.md": "Title\n=======\n"}), [])


class Allowlist(unittest.TestCase):
    FILES = {"crates/engine/src/x.rs": "#[allow(unsafe_code)]\n"}

    def test_stale_entry_fails(self):
        allow = "unsafe-code | crates/engine/src/gone.rs | | was removed\n"
        _, errors = L.run(L.Tree(files=self.FILES), [L.BY_ID["unsafe-code"]], allow)
        self.assertTrue(any("matches nothing" in e for e in errors), errors)

    def test_entry_needs_a_reason_and_a_rule(self):
        _, errors = L.run(L.Tree(files={}), L.RULES, "unsafe-code | a.rs | |\nno-such | a | b | c\n")
        self.assertEqual(len(errors), 2, errors)

    def test_needle_must_be_on_the_line(self):
        allow = "unsafe-code | crates/engine/src/x.rs | something else | a reason\n"
        left, _ = L.run(L.Tree(files=self.FILES), [L.BY_ID["unsafe-code"]], allow)
        self.assertEqual(len(left), 1)


class Diff(unittest.TestCase):
    def test_added_lines(self):
        diff = ("diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,0 +2,3 @@\n+a\n+b\n+c\n"
                "@@ -9 +12 @@\n-x\n+y\ndiff --git a/gone.rs b/gone.rs\n--- a/gone.rs\n+++ /dev/null\n"
                "@@ -1 +0,0 @@\n-z\n")
        self.assertEqual(L.added_lines(diff), {"x.rs": {2, 3, 4, 12}})

    def test_report_says_why_and_how(self):
        f = L.Finding("data-dir", "tools/x.sh", 3, "starts MDM", "run it")
        text = L.report([f], [], annotate=True)
        self.assertIn("tools/x.sh:3: [data-dir]", text)
        self.assertIn("why: ", text)
        self.assertIn("fix: ", text)
        self.assertIn("data-dir-ok: <reason>", text)
        self.assertIn("::error file=tools/x.sh,line=3", text)


class EnglishRow(unittest.TestCase):
    def test_new_unmarked_english_row_fails(self):
        new = {("menu", "Open the folder"): ("Open the folder", False)}
        self.assertEqual(len(reviewed_guard.english_rows("de.tsv", {}, new, [])), 1)

    def test_machine_changed_translated_and_allowed_pass(self):
        new = {("menu", "Open the folder"): ("Open the folder", True),
               ("menu", "&Open"): ("Ö&ffnen", False),
               ("menu", "{name}: {error}"): ("{name}: {error}", False),
               ("menu", "Mister Download Manager"): ("Mister Download Manager", False),
               ("menu", "Status"): ("Status", False)}
        old = {("menu", "Status"): ("Status", True)}
        allowed = reviewed_guard.english_allowed(
            "english-row | i18n/*.tsv | Mister Download Manager | the program's name\n")
        self.assertEqual(reviewed_guard.english_rows("de.tsv", old, new, allowed), [])

    def test_accelerator_does_not_hide_a_copy(self):
        new = {("menu", "&Open the folder"): ("Open the &folder", False)}
        self.assertEqual(len(reviewed_guard.english_rows("fr.tsv", {}, new, [])), 1)


class Repository(unittest.TestCase):
    def test_the_tree_passes_every_rule(self):
        allow = (ROOT / L.ALLOWLIST).read_text(encoding="utf-8")
        left, errors = L.run(L.Tree(root=ROOT), L.RULES, allow)
        self.assertEqual((left, errors), ([], []), L.report(left, errors, annotate=False))


if __name__ == "__main__":
    unittest.main()

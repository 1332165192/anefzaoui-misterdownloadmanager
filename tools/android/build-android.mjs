#!/usr/bin/env node
// The Android build's driver, the same on Windows, macOS, Linux and CI: finds the JDK, the SDK,
// the NDK and Gradle (toolchain.mjs), gives Gradle the versionCode git gives this commit, and
// runs it in android/.
//
//   node tools/android/build-android.mjs <gradle tasks and -P options...>
//       e.g. assembleFullDebug -Pmdm.abis=x86_64
//
//   node tools/android/build-android.mjs release [--out <dir>] [--version-name 0.6.0]
//       [--abis arm64-v8a,armeabi-v7a,x86_64] [--unsigned] [--cargo-profile release] [--fix]
//       [-- <more Gradle options>]
//       The release: the Google Play edition's AAB and the full edition's APKs (one per ABI and
//       a universal one), signed with the key MDM_ANDROID_KEYSTORE_PROPS names (--unsigned: CI's,
//       no key), with release-name.txt, release-notes.txt and SHA256SUMS.txt, in --out
//       (target/android-release by default). Signed, each file's signature is checked, and all
//       must carry the same certificate.
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { preflight } from "./preflight.mjs";
import { writeReleaseMeta } from "./release-meta.mjs";
import {
  ABIS,
  ANDROID,
  ROOT,
  apksignerCommand,
  buildEnv,
  buildTools,
  gitHead,
  gitVersionCode,
  gradleCommand,
  run,
  workspaceVersion,
} from "./toolchain.mjs";

const WIN = process.platform === "win32";

function gradle(tools, args) {
  const env = buildEnv(tools);
  console.log(`gradle ${args.join(" ")}\n  (JDK ${tools.jdk.major}, SDK ${tools.sdk.dir})`);
  const [cmd, a] = gradleCommand(tools.gradle, tools.jdk, args);
  const r = spawnSync(cmd, a, { cwd: ANDROID, stdio: "inherit", env });
  if (r.error) throw r.error;
  return r.status ?? 1;
}

function sha256(file) {
  return crypto.createHash("sha256").update(fs.readFileSync(file)).digest("hex");
}

/** The certificate's SHA-256 apksigner reads from a signed APK (null if it isn't signed). */
function apkCert([java, pre], apk) {
  const r = run(java, [...pre, "verify", "--print-certs", "-v", apk]);
  if (!r.ok) return { ok: false, out: r.out };
  const m = r.out.match(/certificate SHA-256 digest: ([0-9a-f]+)/);
  return { ok: true, cert: m?.[1], out: r.out };
}

/** The certificate's SHA-256 a signed AAB (JAR-signed) carries, through the JDK's keytool. */
function aabCert(jdk, aab) {
  const jarsigner = path.join(jdk.home, "bin", `jarsigner${WIN ? ".exe" : ""}`);
  const v = run(jarsigner, ["-verify", aab]);
  if (!v.ok || !/jar verified/.test(v.out)) return { ok: false, out: v.out };
  const keytool = path.join(jdk.home, "bin", `keytool${WIN ? ".exe" : ""}`);
  const p = run(keytool, ["-printcert", "-jarfile", aab]);
  const m = p.out.match(/SHA256: ([0-9A-F:]+)/);
  return { ok: true, cert: m?.[1].replaceAll(":", "").toLowerCase(), out: v.out };
}

async function release(argv) {
  const arg = (name, fallback) => {
    const i = argv.indexOf(name);
    return i >= 0 ? argv[i + 1] : fallback;
  };
  const unsigned = argv.includes("--unsigned");
  const abis = arg("--abis", Object.keys(ABIS).join(",")).split(",");
  for (const a of abis) if (!ABIS[a]) throw new Error(`unknown ABI ${a} (${Object.keys(ABIS).join(", ")})`);
  const versionName = arg("--version-name", workspaceVersion());
  const out = path.resolve(arg("--out", path.join(ROOT, "target", "android-release")));
  const cargoProfile = arg("--cargo-profile", "release");

  const tools = await preflight({ release: !unsigned, fix: argv.includes("--fix"), abis });
  if (!tools.ok) return 1;
  const versionCode = gitVersionCode();
  if (!versionCode) throw new Error("no versionCode: build from a git checkout");
  console.log(`Release ${versionName} (${versionCode}), commit ${gitHead()}, ${unsigned ? "unsigned" : "signed"}, ${abis.join(" ")}\n`);

  // No file of an earlier build may pass for this one's.
  const outputs = path.join(ANDROID, "app", "build", "outputs");
  for (const d of ["apk", "bundle"]) fs.rmSync(path.join(outputs, d), { recursive: true, force: true });

  // Two Gradle runs with the same version: AGP builds no app bundle while APKs are split per
  // ABI (android/app/build.gradle.kts, splits), so the AAB first, then the split APKs.
  for (const task of ["bundlePlayRelease", "assembleFullRelease"]) {
    const status = gradle(tools, [
      task,
      `-Pmdm.abis=${abis.join(",")}`,
      `-Pmdm.versionName=${versionName}`,
      `-Pmdm.versionCode=${versionCode}`,
      `-Pmdm.cargoProfile=${cargoProfile}`,
      ...(unsigned ? [] : ["-Pmdm.requireSigning=true"]),
      "--no-daemon",
      "--console=plain",
      // Anything after `--` goes to Gradle as it is (--max-workers=2, --offline...).
      ...(argv.includes("--") ? argv.slice(argv.indexOf("--") + 1) : []),
    ]);
    if (status !== 0) return status;
  }

  fs.mkdirSync(out, { recursive: true });
  const prefix = `MisterDownloadManager-${versionName}-android`;
  const suffix = unsigned ? "-unsigned" : "";
  const picked = [];
  const take = (from, name) => {
    if (!fs.existsSync(from)) throw new Error(`the build left no ${from}`);
    const to = path.join(out, name);
    fs.copyFileSync(from, to);
    picked.push(to);
  };
  take(path.join(outputs, "bundle", "playRelease", "app-play-release.aab"), `${prefix}-play${suffix}.aab`);
  const apkDir = path.join(outputs, "apk", "full", "release");
  const apk = (part) => {
    const signed = path.join(apkDir, `app-full-${part}-release.apk`);
    return fs.existsSync(signed) ? signed : path.join(apkDir, `app-full-${part}-release-unsigned.apk`);
  };
  if (abis.length > 1) {
    for (const a of abis) take(apk(a), `${prefix}-${a}${suffix}.apk`);
    take(apk("universal"), `${prefix}-universal${suffix}.apk`);
  } else {
    // One ABI builds no splits: a single APK, named for its ABI.
    const only = fs.readdirSync(apkDir).find((f) => f.endsWith(".apk"));
    take(path.join(apkDir, only ?? "none.apk"), `${prefix}-${abis[0]}${suffix}.apk`);
  }

  if (!unsigned) {
    const bt = buildTools(tools.sdk.dir);
    const apksigner = bt && apksignerCommand(bt, tools.jdk);
    if (!apksigner) throw new Error("no apksigner (build-tools) to check the signatures");
    const certs = new Set();
    for (const f of picked) {
      const c = f.endsWith(".aab") ? aabCert(tools.jdk, f) : apkCert(apksigner, f);
      if (!c.ok || !c.cert) throw new Error(`${path.basename(f)}: its signature doesn't verify\n${c.out}`);
      certs.add(c.cert);
      console.log(`signed  ${path.basename(f)}  certificate SHA-256 ${c.cert}`);
    }
    if (certs.size !== 1) throw new Error(`the files carry ${certs.size} certificates, not one`);
  }

  writeReleaseMeta({ out, versionName, versionCode });
  const files = fs.readdirSync(out).filter((f) => f !== "SHA256SUMS.txt").sort();
  const sums = files.map((f) => `${sha256(path.join(out, f))}  ${f}`);
  fs.writeFileSync(path.join(out, "SHA256SUMS.txt"), `${sums.join("\n")}\n`);
  console.log(`\n${out}:\n${sums.map((s) => `  ${s}`).join("\n")}`);
  return 0;
}

async function main() {
  const argv = process.argv.slice(2);
  if (!argv.length) {
    console.error("usage: node tools/android/build-android.mjs <gradle tasks...> | release [options]");
    return 2;
  }
  if (argv[0] === "release") return release(argv.slice(1));
  const tools = await preflight({ release: false, fix: argv.includes("--fix"), abis: abisOf(argv) });
  if (!tools.ok) return 1;
  const args = argv.filter((a) => a !== "--fix");
  const code = gitVersionCode();
  if (code && !args.some((a) => a.startsWith("-Pmdm.versionCode="))) args.push(`-Pmdm.versionCode=${code}`);
  return gradle(tools, args);
}

/** The ABIs a Gradle command line builds (-Pmdm.abis=...; arm64-v8a by default, as the build's). */
function abisOf(argv) {
  const p = argv.find((a) => a.startsWith("-Pmdm.abis="));
  return p ? p.slice("-Pmdm.abis=".length).split(",") : ["arm64-v8a"];
}

main().then(
  (code) => process.exit(code),
  (e) => {
    console.error(`build-android: ${e.message}`);
    process.exit(1);
  },
);

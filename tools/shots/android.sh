#!/usr/bin/env bash
# The phone's screens in an Android emulator, each in light and dark, in English, German (a long
# language) and Arabic (right to left), each again at Android's font size 1.3 (and English at
# 2.0, the largest), then on a tablet's screen in light and dark: the pictures a change to the
# phone's layout is looked at with (.github/workflows/android.yml uploads them; compare them
# with the design's screens). Every screen is reached as a person reaches it, or through the
# debug build's test extra (`show:<window>`, the desktop's `/show`); nothing is drawn by hand.
#
#   tools/shots/android.sh <full debug apk> <out folder>
#
# Needs adb with one emulator, and the lab server (mdm-labserver's `labserver`) listening on the
# host's 127.0.0.1:8090 (the emulator's 10.0.2.2). The app's data is its own and is cleared
# before each language.
set -euo pipefail

APK=$1
OUT=$2
mkdir -p "$OUT"

PKG=com.misterdownloadmanager.android.debug
ACTIVITY=com.misterdownloadmanager.android.MainActivity
TEST=com.misterdownloadmanager.android.TEST_DOWNLOAD
LAB=http://10.0.2.2:8090

# `$1` as one argument of a command `adb shell` hands the device's shell: in single quotes.
device_arg() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

# The test extra: an address downloaded at once, or `show:<window>`.
send() { adb shell am start -n "$PKG/$ACTIVITY" --es "$TEST" "$(device_arg "$1")" > /dev/null; }
show() { send "show:$1"; sleep "${2:-3}"; }
back() { adb shell input keyevent KEYCODE_BACK; sleep 2; }
# A system dialog over the app (an emulator's "isn't responding") is closed first.
shot() {
  adb shell am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS > /dev/null 2>&1 || true
  sleep 1
  adb exec-out screencap -p > "$OUT/$1.png"
  echo "shot $1"
}
night() { adb shell cmd uimode night "$1" > /dev/null; sleep 4; }

# A link handed to MDM as a browser's Share hands it: the "Add a link" sheet opens for it.
share() {
  adb shell am start -n "$PKG/$ACTIVITY" -a android.intent.action.SEND -t text/plain \
    --es android.intent.extra.TEXT "$(device_arg "$1")" > /dev/null
  sleep 4
}

# The app with its data cleared, in language `$1` (the first start's setup already answered),
# and six downloads from the lab server: three finished, one paused, two running.
start_in() {
  local lang=$1
  adb shell am force-stop "$PKG" || true
  adb shell pm clear "$PKG" > /dev/null
  # The last language's files, so these keep their names (and the emulator its room).
  adb shell rm -rf /sdcard/Download/MisterDownloadManager
  adb shell pm grant "$PKG" android.permission.POST_NOTIFICATIONS || true
  printf '{"next_id":1,"items":[],"settings":{"language":"%s","language_asked":true,"helpers_asked":true,"extension_never_ask":true,"show_progress":false}}' "$lang" > "$OUT/.seed.json"
  adb push "$OUT/.seed.json" /data/local/tmp/mdm-seed.json > /dev/null
  adb shell chmod 644 /data/local/tmp/mdm-seed.json
  adb shell run-as "$PKG" mkdir -p files/mdm
  adb shell run-as "$PKG" cp /data/local/tmp/mdm-seed.json files/mdm/downloads.json
  rm -f "$OUT/.seed.json"
  adb shell am start -W -n "$PKG/$ACTIVITY" > /dev/null
  sleep 12
  # Finished ones first (fast), then one to pause, then two that run through the pictures.
  send "$LAB/gen/34M/blender-5.0-linux-x64.tar.xz"
  send "$LAB/gen/6M/podcast-episode-142.mp3"
  send "$LAB/gen/3M/annual-report-2026.pdf"
  sleep 10
  send "$LAB/gen/700M/big-buck-bunny.mkv?rate=512K&max_conns=2"
  sleep 6
  send "$LAB/gen/1G/ubuntu-26.04-desktop-amd64.iso?rate=128K"
  send "$LAB/gen/1500M/sintel-4k.mp4?rate=192K"
  sleep 12
}

# Every screen in the mode the phone is in now, named `<lang>-<mode>-<screen>`.
screens() {
  local tag=$1
  show phone-tab:downloads 4
  shot "$tag-main"
  share "$LAB/gen/352M/blender-5.0-linux-x64-copy.tar.xz"
  shot "$tag-addlink"
  back
  show progress 5
  shot "$tag-details"
  back
  show video-subs 5
  shot "$tag-video"
  back
  show phone-tab:browser 3
  shot "$tag-browser"
  show phone-tab:settings 3
  shot "$tag-settings"
  show phone-tab:downloads 2
}

adb install -r "$APK" > /dev/null
adb shell settings put system accelerometer_rotation 0
adb shell settings put system user_rotation 0
adb shell settings put system font_scale 1.0
adb shell wm size > "$OUT/screen.txt"
adb shell wm density >> "$OUT/screen.txt"

for lang in en de ar; do
  echo "== $lang"
  start_in "$lang"
  # The download at 512K paused, as its own Pause does (it ran first: its bar is partly there).
  show pause:big-buck-bunny.mkv 2
  for mode in no yes; do
    night "$mode"
    [ "$mode" = yes ] && m=dark || m=light
    screens "$lang-$m"
  done
  # Android's font size (Settings → Display → Font size) at 1.3, and in English at its largest,
  # 2.0: text grows, so rows, bars and sheets must make room, nothing overlapping or cut
  # (`<lang>-<mode>-font130-<screen>`, `en-<mode>-font200-<screen>`).
  for scale in 1.3 2.0; do
    [ "$scale" = 2.0 ] && [ "$lang" != en ] && continue
    adb shell settings put system font_scale "$scale"
    sleep 3
    [ "$scale" = 1.3 ] && f=font130 || f=font200
    for mode in no yes; do
      night "$mode"
      [ "$mode" = yes ] && m=dark || m=light
      screens "$lang-$m-$f"
    done
  done
  adb shell settings put system font_scale 1.0
  sleep 3
  night no
  if [ "$lang" = en ]; then
    echo "== en, a tablet's screen (800 x 1280 dp)"
    adb shell wm size 1600x2560
    adb shell wm density 320
    sleep 6
    for mode in no yes; do
      night "$mode"
      [ "$mode" = yes ] && m=dark || m=light
      show phone-tab:downloads 3
      shot "tablet-$m-main"
      share "$LAB/gen/352M/blender-5.0-linux-x64-copy.tar.xz"
      shot "tablet-$m-addlink"
      back
    done
    night no
    adb shell wm size reset
    adb shell wm density reset
    sleep 4
  fi
  adb shell run-as "$PKG" cat files/mdm/logs/mdm.log > "$OUT/$lang-app.log" 2> /dev/null || true
done
adb logcat -d > "$OUT/shots-logcat.txt" || true
adb uninstall "$PKG" > /dev/null || true
ls "$OUT"

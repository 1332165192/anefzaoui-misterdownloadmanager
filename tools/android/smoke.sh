#!/usr/bin/env bash
# The Android app's smoke test in an emulator (.github/workflows/android.yml): both editions'
# debug APKs installed and started, a download from the lab server run with the app in the
# background, and its notification read twice to see it move; the screen turned and grown to a
# tablet's; a queue that goes on and finishes with the app in the background; the Play edition
# refusing YouTube addresses by each way a link comes in. Screenshots, the notifications and the
# app's log go to $OUT.
#
#   tools/android/smoke.sh <full.apk> <play.apk> <out folder>
#
# Needs adb with one emulator, and the lab server (mdm-labserver's `labserver`) listening on the
# host's 127.0.0.1:8090 (the emulator's 10.0.2.2).
set -euo pipefail

FULL_APK=$1
PLAY_APK=$2
OUT=$3
mkdir -p "$OUT"

PKG=com.misterdownloadmanager.android.debug
ACTIVITY=com.misterdownloadmanager.android.MainActivity
TEST=com.misterdownloadmanager.android.TEST_DOWNLOAD
TEST_QUEUE=com.misterdownloadmanager.android.TEST_QUEUE
# 48 MB at 256 KB/s over one connection: still running for the whole test. The lab server's rate
# is per connection, so without max_conns MDM's several connections finished it in ~20 s, before
# the second look at the notification (CI run 46209215041). Its `&` must reach the device's shell
# quoted (`device_arg`): unquoted, that shell ended the command there and the address lost
# `max_conns=1` (CI run 46213153221: 16 MB in 8 s).
FILE_URL="http://10.0.2.2:8090/gen/48M/smoke.bin?rate=256K&max_conns=1"
# The queue's files: 4 MB at 64 KB/s a connection, several seconds each.
QUEUE_FILES=5

shot() { adb exec-out screencap -p > "$OUT/$1.png"; }
fail() { echo "FAIL: $*" >&2; exit 1; }

# Whatever step fails, what the system and the app said is kept (the logs below were only saved
# at the end of each edition's part, so an early failure left none). Two failures seen in CI had
# nothing to read: `adb uninstall` answering "Failure calling service package: Broken pipe (32)"
# (Binder's DEAD_OBJECT, the package service gone in the middle of the call) after every check had
# passed, and a black screen 15 s after the start, the download never asked for.
keep_evidence() {
  local status=$?
  [ "$status" -eq 0 ] && return 0
  set +e
  echo "== the test failed (exit $status): keeping the evidence in $OUT/failed-*"
  sleep 5
  adb logcat -b all -d > "$OUT/failed-logcat.txt" 2>&1
  echo "-- the crash buffer:"
  adb logcat -b crash -d 2>&1 | tail -n 80
  adb shell run-as "$PKG" cat files/mdm/logs/mdm.log > "$OUT/failed-app.log" 2>&1
  adb shell pidof "$PKG" > "$OUT/failed-state.txt" 2>&1
  {
    echo "-- boot completed / system_server pid"
    adb shell getprop sys.boot_completed
    adb shell pidof system_server
    echo "-- activities"
    adb shell dumpsys activity activities | grep -E 'mResumedActivity|topResumedActivity|mFocusedApp'
    echo "-- the app's jobs"
    adb shell dumpsys jobscheduler | grep -F -A 12 "$PKG"
    echo "-- the app's frames"
    adb shell dumpsys gfxinfo "$PKG" | head -40
  } >> "$OUT/failed-state.txt" 2>&1
  adb exec-out screencap -p > "$OUT/failed-screen.png" 2>/dev/null
  echo "-- the end of the app's log:"
  tail -n 40 "$OUT/failed-app.log"
}
trap keep_evidence EXIT

# MDM's transfer job (a user-initiated data transfer job, TransferJob) stays for a few seconds
# after its last download (IDLE_AFTER in crates/app/src/android/notices.rs) and then ends itself.
# Uninstalling the app while it still runs crashed the emulator's system process (Android 14,
# API 34): JobNotificationCoordinator.removeNotificationAssociation cancels the job's notification
# for a package already gone ("SecurityException: Caller ... cannot post for pkg ..."), so
# `adb uninstall` answered "Failure calling service package: Broken pipe (32)" (CI run
# 46252670770). An Android bug, not MDM's; the test waits as a user would for the job to end, and
# a job that never ends fails it. Only a registered job's own line counts (`JOB #u0a192/1: 3e8d627
# <package>/<service>`): the same dump lists the job's history too, which names it long after it
# ended (CI run 46255814918 failed on that).
transfer_job() {
  adb shell dumpsys jobscheduler "$PKG" \
    | grep -qE "^ *JOB #[^ ]+: [0-9a-f]+ ${PKG//./\\.}/com\\.misterdownloadmanager\\.android\\.TransferJob"
}
no_transfer_job() { ! transfer_job; }
uninstall_app() {
  wait_for 30 no_transfer_job || {
    adb shell dumpsys jobscheduler "$PKG" > "$OUT/$1-jobs-at-uninstall.txt" 2>&1 || true
    fail "MDM's transfer job still runs 30 s after the $1 edition's last download (see $1-jobs-at-uninstall.txt)"
  }
  adb uninstall "$PKG" || fail "adb uninstall failed after the $1 edition's checks"
}

# `$1` as one argument of a command `adb shell` hands the device's shell: in single quotes.
device_arg() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

# The app's own notifications, as the system holds them (text and progress).
notes() {
  adb shell dumpsys notification --noredact \
    | awk -v pkg="$PKG" '/NotificationRecord/ { keep = index($0, "pkg=" pkg) > 0 } keep' \
    | grep -E 'android\.(title|text|progress|subText)=' || true
}

# The progress figure of the download's own notification (its title is the file's name), never the
# summary's or "Download complete"'s (both carry progress 0); 100 once that file's download is
# complete, so a download that finished in the background counts as moving.
progress() {
  notes | awk '
    /android\.title=/ { t = $0 }
    /android\.text=/ && t ~ /Download complete/ && $0 ~ /smoke\.bin/ { done = 1 }
    /android\.progress=/ && t ~ /smoke\.bin/ && p == "" { match($0, /[0-9]+/); p = substr($0, RSTART, RLENGTH) }
    END { if (done) print 100; else if (p != "") print p }'
}

# How many of the queue's files have their "Download complete" notification.
queue_done() {
  notes | awk '
    /android\.title=/ { t = $0 }
    /android\.text=/ && t ~ /Download complete/ && match($0, /queue[0-9]+\.bin/) { seen[substr($0, RSTART, RLENGTH)] = 1 }
    END { n = 0; for (k in seen) n++; print n }'
}

# The app's log (files/mdm/logs/mdm.log, a debug build's, read as the app).
app_log() {
  adb shell run-as "$PKG" cat files/mdm/logs/mdm.log 2>/dev/null || true
}

queue_started() { notes | grep -q 'queue1\.bin'; }
queue_finished() { [ "$(queue_done)" -ge "$QUEUE_FILES" ]; }
refusals() { app_log | grep -c "an address this edition doesn't download from" || true; }
refused_all() { [ "$(refusals)" -ge 3 ]; }

in_front() {
  adb shell dumpsys activity activities | grep -E 'mResumedActivity|topResumedActivity' | grep -q "$PKG"
}

wait_for() { # seconds, then a command that must succeed
  local left=$1; shift
  until "$@"; do
    left=$((left - 1))
    [ "$left" -gt 0 ] || return 1
    sleep 1
  done
}

echo "== the full edition"
adb install -r "$FULL_APK"
adb shell pm grant "$PKG" android.permission.POST_NOTIFICATIONS || true
adb shell wm size > "$OUT/screen.txt"
adb shell wm density >> "$OUT/screen.txt"
cat "$OUT/screen.txt"
adb logcat -c
adb shell am start -W -n "$PKG/$ACTIVITY"
wait_for 60 sh -c "adb shell pidof $PKG >/dev/null" || fail "the app didn't start"
# The first frames (fonts, the list) before the first picture.
sleep 15
adb shell pidof "$PKG" >/dev/null || fail "the app ended after starting"
shot 01-started

echo "== a download, then the app in the background"
adb shell am start -n "$PKG/$ACTIVITY" --es "$TEST" "$(device_arg "$FILE_URL")"
wait_for 60 sh -c "[ -n \"\$(adb shell dumpsys notification --noredact | grep -F 'pkg=$PKG' | head -1)\" ]" \
  || fail "no notification for the download"
sleep 5
shot 02-downloading
adb shell input keyevent KEYCODE_HOME
sleep 3
adb shell dumpsys activity activities | grep -E 'mResumedActivity|topResumedActivity' > "$OUT/top-activity.txt" || true
grep -q "$PKG" "$OUT/top-activity.txt" && fail "the app is still in front"
first=$(progress)
notes > "$OUT/notification-1.txt"
sleep 8
second=$(progress)
notes > "$OUT/notification-2.txt"
echo "progress in the background: $first% then $second%"
[ -n "$first" ] && [ -n "$second" ] || fail "the notification shows no progress"
[ "$first" -lt 100 ] || fail "the download was already complete before the test looked (the test's file is too fast)"
[ "$second" -gt "$first" ] || fail "the notification didn't move while the app was in the background ($first -> $second)"
adb shell cmd statusbar expand-notifications
sleep 2
shot 03-notification-in-background
adb shell cmd statusbar collapse
adb shell dumpsys jobscheduler | grep -F -A4 "$PKG" > "$OUT/jobs.txt" || true
grep -qi "user-initiated\|USER_INITIATED\|ui=true\|isUserInitiated" "$OUT/jobs.txt" \
  && echo "a user-initiated data transfer job runs" \
  || echo "note: no user-initiated job line in dumpsys (see jobs.txt)"
# Back to the app: its list goes on from where it was.
adb shell am start -n "$PKG/$ACTIVITY"
sleep 5
shot 04-back-in-front

echo "== turned, and on a tablet's screen: the same app goes on (no restart, no crash)"
pid=$(adb shell pidof "$PKG" | tr -d '\r')
adb shell settings put system accelerometer_rotation 0
adb shell settings put system user_rotation 1
sleep 5
shot 05-landscape
adb shell settings put system user_rotation 0
# A 10-inch tablet's screen (800 x 1280 dp), as a large screen or an unfolded phone gives it.
adb shell wm size 1600x2560
adb shell wm density 320
sleep 6
shot 06-tablet
adb shell settings put system user_rotation 1
sleep 5
shot 07-tablet-landscape
adb shell settings put system user_rotation 0
adb shell wm size reset
adb shell wm density reset
sleep 4
now=$(adb shell pidof "$PKG" | tr -d '\r')
[ -n "$now" ] || fail "the app ended when the screen turned or grew"
[ "$now" = "$pid" ] || fail "the app was started again when the screen turned or grew ($pid -> $now)"
# Back at the phone's own density: every letter drawn, at the display's density.
sleep 3
shot 08-phone-density

echo "== a queue, finished with the app in the background"
urls=""
for n in $(seq "$QUEUE_FILES"); do
  urls="$urls http://10.0.2.2:8090/gen/4M/queue$n.bin?rate=64K"
done
adb shell am start -n "$PKG/$ACTIVITY" --es "$TEST_QUEUE" "$(device_arg "$urls")"
wait_for 60 queue_started || fail "the queue didn't start"
adb shell input keyevent KEYCODE_HOME
sleep 3
in_front && fail "the app is still in front for the queue"
started_bg=$(queue_done)
echo "queue: $started_bg of $QUEUE_FILES complete when the app went to the background"
[ "$started_bg" -lt "$QUEUE_FILES" ] || fail "the queue was over before the app went to the background (its files are too fast)"
wait_for 300 queue_finished \
  || fail "the queue didn't finish in the background ($(queue_done) of $QUEUE_FILES complete)"
in_front && fail "the app came to the front during the queue"
notes > "$OUT/queue-notifications.txt"
echo "queue: all $QUEUE_FILES complete with the app in the background"
adb shell cmd statusbar expand-notifications
sleep 2
shot 09-queue-done-in-background
adb shell cmd statusbar collapse
app_log > "$OUT/full-app.log"
adb logcat -d > "$OUT/full-logcat.txt" || true
uninstall_app full

echo "== the Play edition: YouTube addresses refused, however they come in"
adb install -r "$PLAY_APK"
adb shell pm grant "$PKG" android.permission.POST_NOTIFICATIONS || true
adb shell am start -W -n "$PKG/$ACTIVITY"
wait_for 60 sh -c "adb shell pidof $PKG >/dev/null" || fail "the Play edition didn't start"
sleep 15
# The test extra, a Share of a text with the link, a link opened with MDM (with its type, as a
# browser hands a download over): three refusals, each said, nothing downloaded.
adb shell am start -n "$PKG/$ACTIVITY" --es "$TEST" "$(device_arg "https://www.youtube.com/watch?v=aqz-KE-bpKQ")"
adb shell am start -n "$PKG/$ACTIVITY" -a android.intent.action.SEND -t text/plain \
  --es android.intent.extra.TEXT "$(device_arg "Look at this https://youtu.be/aqz-KE-bpKQ")"
adb shell am start -n "$PKG/$ACTIVITY" -a android.intent.action.VIEW -t video/mp4 \
  -d "$(device_arg "https://rr1---sn-test.googlevideo.com/videoplayback?id=1")"
wait_for 30 refused_all \
  || fail "the Play edition didn't refuse every YouTube address ($(refusals) of 3 refused)"
sleep 2
shot 10-play-refuses-youtube
app_log > "$OUT/play-app.log"
adb logcat -d > "$OUT/play-logcat.txt" || true
notes > "$OUT/play-notifications.txt"
[ -s "$OUT/play-notifications.txt" ] && fail "the Play edition started a download for YouTube"
adb shell pidof "$PKG" >/dev/null || fail "the Play edition ended"
uninstall_app play
echo "smoke test passed"

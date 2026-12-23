#!/usr/bin/env bash
# Build the Android app and try it for real on an emulator: unit tests, the on-device tests (they tap through the whole app
# and photograph each screen), then the signed release APK. Everything ends up in dist/android-test.zip.
#
#   scripts/test-android.sh            with a running emulator, or it starts the first one it finds
#   scripts/test-android.sh --no-release   without the release APK (no signing key on this machine)
#
# Only ever an emulator: the tests make and delete profiles. A phone that is plugged in is left alone.
set -euo pipefail
cd "$(dirname "$0")/.."
export JAVA_HOME="${JAVA_HOME:-$HOME/.local/jdk21}" ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"
release=1; [ "${1:-}" = "--no-release" ] && release=0
out=dist/android-test; rm -rf "$out" "$out.zip"; mkdir -p "$out"

say() { echo "== $*"; }
running() { adb devices | awk '$2 == "device" && $1 ~ /^emulator-/ { print $1; exit }'; }

# The emulator starts while Gradle builds.
started=""
dev=$(running)
if [ -z "$dev" ]; then
  avd=$(emulator -list-avds 2>/dev/null | grep -v '^INFO' | head -1 || true)
  if [ -z "$avd" ]; then echo "No emulator is running and none is set up (emulator -list-avds is empty)." >&2; exit 2; fi
  say "starting the emulator $avd"
  emulator -avd "$avd" -no-window -no-audio -no-boot-anim -no-snapshot-save -gpu swiftshader_indirect > "$out/emulator.log" 2>&1 &
  started=$!
fi
finish() { [ -n "$started" ] && kill "$started" 2>/dev/null; (cd dist && zip -qr android-test.zip android-test); echo "results: $out.zip"; }
trap finish EXIT

say "building"
(cd android && ./gradlew --quiet :app:testReleaseUnitTest :app:assembleDebug :app:assembleDebugAndroidTest) 2>&1 | tee "$out/build.txt"
if [ $release = 1 ]; then scripts/build-android.sh; cp dist/wisp-android.apk "$out/"; fi

for _ in $(seq 1 90); do dev=$(running); [ -n "$dev" ] && [ "$(adb -s "$dev" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ] && break; sleep 2; done
[ -n "$dev" ] || { echo "The emulator did not start; see $out/emulator.log" >&2; exit 2; }
a() { adb -s "$dev" "$@"; }
if a shell pm path app.wisp > /dev/null 2>&1; then echo "wisp is already installed on $dev. Uninstall it there first if nothing in it matters." >&2; exit 2; fi

{ a shell getprop ro.build.fingerprint; a shell dumpsys webviewupdate | grep -i "current webview" || true; } | tee "$out/device.txt"
a shell settings put global window_animation_scale 0; a shell settings put global transition_animation_scale 0
a logcat -c || true

# Right after it starts, an emulator is busy with itself and its System UI may hang. Wait until it has mostly nothing to do.
say "waiting for the emulator to calm down"
calm=0
for _ in $(seq 1 30); do
  idle=$(a shell 'head -1 /proc/stat; sleep 3; head -1 /proc/stat' 2>/dev/null | tr -d '\r' | awk '/^cpu/ { t = 0; for (n = 2; n <= 9; n++) t += $n; i = $5 + $6; if (seen) print int(100 * (i - i0) / (t - t0 + 0.001)); i0 = i; t0 = t; seen = 1 }' || true)
  [ -n "$idle" ] || break
  if [ "$idle" -ge 80 ]; then calm=$((calm + 1)); else calm=0; fi
  [ $calm -ge 2 ] && break
done
echo "idle: ${idle:-unknown}%" | tee -a "$out/device.txt"

say "on-device tests"
a install -t android/app/build/outputs/apk/debug/app-debug.apk > /dev/null
a install -t android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk > /dev/null
a shell am instrument -w app.wisp.test/androidx.test.runner.AndroidJUnitRunner 2>&1 | tee "$out/tests.txt"
a exec-out run-as app.wisp tar c -C files shots 2>/dev/null | tar x -C "$out" || true
a logcat -d -v time > "$out/logcat.txt" || true
a uninstall app.wisp.test > /dev/null; a uninstall app.wisp > /dev/null
ok=0; grep -q "^OK (" "$out/tests.txt" && ok=1

if [ $release = 1 ]; then
  say "the release APK"
  a logcat -c || true
  a install "$out/wisp-android.apk" > /dev/null
  a shell pm grant app.wisp android.permission.POST_NOTIFICATIONS 2>/dev/null || true
  a shell am start -W -n app.wisp/.MainActivity > /dev/null; sleep 3
  a exec-out screencap -p > "$out/release-1-first.png"
  a shell input tap 540 420; sleep 1; a shell input text first; a shell input keyevent 66; sleep 12
  a exec-out screencap -p > "$out/release-2-profile.png"
  # The Menu button is only there once a profile is open.
  opened=0; for _ in 1 2 3; do a exec-out uiautomator dump /dev/tty 2>/dev/null | grep -q 'content-desc="Menu"' && { opened=1; break; }; sleep 2; done
  a shell am start -W -a android.intent.action.VIEW -d "https://example.com" app.wisp > /dev/null; sleep 3
  a exec-out screencap -p > "$out/release-3-link.png"
  a logcat -d -v time > "$out/release-logcat.txt" || true
  if [ -z "$(a shell pidof app.wisp)" ] || grep -q "FATAL EXCEPTION" "$out/release-logcat.txt"; then echo "RELEASE APK CRASHED" | tee -a "$out/tests.txt"; ok=0; elif [ $opened = 0 ]; then echo "RELEASE APK OPENED NO PROFILE, see release-2-profile.png" | tee -a "$out/tests.txt"; ok=0
  else echo "release APK: runs and opens a profile" | tee -a "$out/tests.txt"; fi
  a uninstall app.wisp > /dev/null
  (cd "$out" && sha256sum wisp-android.apk | tee wisp-android.apk.sha256)
fi
[ $ok = 1 ] && say "all passed" || { say "FAILED: see $out/tests.txt"; exit 1; }

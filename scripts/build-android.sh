#!/usr/bin/env bash
# Build a signed release APK: dist/wisp-android.apk. Signing secrets come from ~/.config/wisp/signing.env.
set -euo pipefail
cd "$(dirname "$0")/../android"
export JAVA_HOME="${JAVA_HOME:-$HOME/.local/jdk21}" ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
stop() { echo "build-android: $*" >&2; exit 1; }
[ -f "$HOME/.config/wisp/signing.env" ] || stop "no signing key: $HOME/.config/wisp/signing.env is missing (see README, Android)"
[ -x "$JAVA_HOME/bin/java" ] || stop "no JDK 21 in $JAVA_HOME: set JAVA_HOME"
[ -d "$ANDROID_HOME" ] || stop "no Android SDK in $ANDROID_HOME: set ANDROID_HOME"
set -a; . "$HOME/.config/wisp/signing.env"; set +a
./gradlew --quiet :app:testReleaseUnitTest :app:assembleRelease
mkdir -p ../dist
cp app/build/outputs/apk/release/app-release.apk ../dist/wisp-android.apk
echo "dist/wisp-android.apk"

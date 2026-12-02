#!/usr/bin/env bash
# Build a signed release APK: dist/wisp-android.apk. Signing secrets come from ~/.config/wisp/signing.env.
set -euo pipefail
cd "$(dirname "$0")/../android"
export JAVA_HOME="${JAVA_HOME:-$HOME/.local/jdk21}" ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
set -a; . "$HOME/.config/wisp/signing.env"; set +a
./gradlew --quiet :app:testReleaseUnitTest :app:assembleRelease
mkdir -p ../dist
cp app/build/outputs/apk/release/app-release.apk ../dist/wisp-android.apk
echo "dist/wisp-android.apk"

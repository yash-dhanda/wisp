#!/usr/bin/env bash
# Build a signed release APK: dist/wisp-android.apk. Signing secrets come from ~/.config/wisp/signing.env, or, when that
# file is not there, from ~/.config/wisp/wisp.keystore with the password typed now (it is not saved anywhere).
set -euo pipefail
cd "$(dirname "$0")/../android"
export JAVA_HOME="${JAVA_HOME:-$HOME/.local/jdk21}" ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
stop() { echo "build-android: $*" >&2; exit 1; }
# The certificate every release from 0.4.0 on is signed with. An APK signed with another one cannot update the app.
CERT=48e95b71e27d825836b9ed57c0921ddf31956ed7159f632a0acd18fae7ba4657
keystore="$HOME/.config/wisp/wisp.keystore"
[ -f "$HOME/.config/wisp/signing.env" ] || [ -f "$keystore" ] || stop "no signing key: neither $HOME/.config/wisp/signing.env nor $keystore is there (see README, Android)"
[ -x "$JAVA_HOME/bin/java" ] || stop "no JDK in $JAVA_HOME: set JAVA_HOME"
[ -d "$ANDROID_HOME" ] || stop "no Android SDK in $ANDROID_HOME: set ANDROID_HOME"
daemon=()
if [ -f "$HOME/.config/wisp/signing.env" ]; then
    set -a; . "$HOME/.config/wisp/signing.env"; set +a
else
    read -rsp "Password of $keystore: " WISP_KEYSTORE_PASSWORD || stop "no password given"
    echo
    WISP_KEYSTORE="$keystore"
    if command -v cygpath >/dev/null; then WISP_KEYSTORE="$(cygpath -m "$keystore")"; fi
    export WISP_KEYSTORE WISP_KEYSTORE_PASSWORD WISP_KEY_ALIAS=wisp
    daemon=(--no-daemon) # a Gradle that stays running would keep the password
fi
./gradlew --quiet ${daemon[@]+"${daemon[@]}"} :app:testReleaseUnitTest :app:assembleRelease
apk=app/build/outputs/apk/release/app-release.apk
[ -f "$apk" ] || stop "the build made no signed APK"
signer="$(ls -d "$ANDROID_HOME"/build-tools/*/ | sort -V | tail -1)lib/apksigner.jar"
certs="$("$JAVA_HOME/bin/java" -jar "$signer" verify --print-certs "$apk")" || stop "the APK's signature does not check out"
echo "$certs" | grep 'certificate SHA-256'
echo "$certs" | grep -qi "certificate SHA-256 digest: $CERT" || stop "signed with another key than wisp's: not copied to dist/"
mkdir -p ../dist
cp "$apk" ../dist/wisp-android.apk
echo "dist/wisp-android.apk"

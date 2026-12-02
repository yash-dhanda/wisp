# wisp for Android Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A native Android wisp: one isolated WebView per profile, as many awake as free RAM allows, a card-grid switcher, pages that keep running with the app closed, and no app crash when Android kills a page's engine.

**Architecture:** Pure Kotlin units (names, rules, pool, profile store) with JVM tests; an app-wide `Hub` that owns every awake WebView and talks to Compose through a `StateFlow`; a foreground `KeeperService` that keeps the process and pages alive; one `MainActivity` hosting two Compose screens (browser, switcher). Spec: `docs/superpowers/specs/2026-12-03-phone-apps-design.md`.

**Tech Stack:** Kotlin 2.2.20, Android Gradle Plugin 8.13.1, Gradle 9.1.0 (fallback 8.14.3), Jetpack Compose (BOM 2024.09.03, Material 3), androidx.webkit 1.14.0 (`ProfileStore`, `WebViewCompat.setProfile`), JUnit 4, AndroidX Test. JDK 21 extracted into `~/.local/jdk21` (no sudo).

## Global Constraints

- Everything Android lives in `android/` at the repo root; the desktop app is not touched.
- `minSdk = 26`, `compileSdk = 36`, `targetSdk = 36`, application id and namespace `app.wisp`.
- Profile names: `[A-Za-z0-9_-]{1,64}`, the same rule as desktop; it is also the path guard.
- Every profile's WebView gets its own androidx.webkit profile, named `w` + 32 hex characters from the profile folder's `engine_id` file. If `WebViewFeature.MULTI_PROFILE` is unsupported, no profile opens and the user is told to update Android System WebView.
- No awake cap by default; the free-RAM floor (low-memory threshold + 400 MB unless set) decides.
- `onRenderProcessGone` always returns `true`; the app must never crash because a page died.
- Ad host list comes from `src/blocked_hosts.txt` (copied into assets at build time), never duplicated by hand.
- Out of scope: per-profile proxies, fingerprint changes, scripted actions across profiles.
- No new dependencies beyond those listed in Task 1.
- Commits: small, one per task at least, pushed to `master`; no AI attribution lines (user rule).
- Commands use `export JAVA_HOME=$HOME/.local/jdk21 ANDROID_HOME=$HOME/Android/Sdk` first.

## File Structure

```
android/
  settings.gradle.kts, build.gradle.kts, gradle.properties, gradlew, gradle/wrapper/*
  app/build.gradle.kts, app/proguard-rules.pro
  app/src/main/AndroidManifest.xml
  app/src/main/res/values/themes.xml, app/src/main/res/drawable/ic_launcher*.xml, ic_stat_wisp.xml
  app/src/main/java/app/wisp/
    Names.kt        validName, initials, avatarColour, addressOf
    Rules.kt        hostOf, Rules (ad hosts), Kind, kindOf, liteBlocks
    Pool.kt         Awake, Limits, Pool.toSleep / wakeOrder / canWake
    Profiles.kt     the profile folders on disk
    Engine.kt       one isolated WebView per profile, PageEvents
    Hub.kt          awake WebViews, memory, crash guard, HubState
    KeeperService.kt  foreground service + notification
    WispApp.kt      Application: builds the Hub, notification channel, onTrimMemory
    MainActivity.kt  activity, back handling, file chooser, permissions, downloads, fullscreen
    ui/Theme.kt, ui/Avatar.kt, ui/BrowserScreen.kt, ui/SwitcherScreen.kt
  app/src/test/java/app/wisp/  NamesTest, RulesTest, PoolTest, ProfilesTest
  app/src/androidTest/java/app/wisp/  TestSite.kt, HubTest.kt
scripts/build-android.sh
```

---

### Task 1: Toolchain and an empty app that builds

**Files:**
- Create: `android/settings.gradle.kts`, `android/build.gradle.kts`, `android/gradle.properties`, `android/app/build.gradle.kts`, `android/app/proguard-rules.pro`, `android/app/src/main/AndroidManifest.xml`, `android/app/src/main/res/values/themes.xml`, `android/app/src/main/java/app/wisp/MainActivity.kt` (placeholder), `android/.gitignore`
- Generate: `android/gradlew`, `android/gradlew.bat`, `android/gradle/wrapper/*`

**Interfaces:**
- Produces: a Gradle project where `./gradlew :app:assembleDebug` and `./gradlew :app:testDebugUnitTest` run.

- [ ] **Step 1: Install JDK 21 in user space from the pacman mirror, checked against the signed sync database**

```bash
mkdir -p ~/.local/src/jdk21 && cd ~/.local/src/jdk21
for url in $(pacman -Sp jdk21-openjdk java-environment-common java-runtime-common | grep -E 'jdk21-openjdk|java-(environment|runtime)-common'); do curl -fsSLO "$url"; done
# Each package's SHA256 from the local sync databases (which pacman verified when it synced):
for f in *.pkg.tar.zst; do
  want=$(for db in /var/lib/pacman/sync/*.db; do bsdtar -xOf "$db" "*/desc" 2>/dev/null; done | awk -v f="$f" '/^%FILENAME%/{getline n} /^%SHA256SUM%/{getline s; if (n==f) print s}')
  echo "$want  $f" | sha256sum -c -
done
mkdir -p ~/.local/jdk-root && for f in *.pkg.tar.zst; do bsdtar -xf "$f" -C ~/.local/jdk-root; done
ln -sfn ~/.local/jdk-root/usr/lib/jvm/java-21-openjdk ~/.local/jdk21
~/.local/jdk21/bin/java -version
```
Expected: three `OK` lines, then `openjdk version "21.0.13"`.

- [ ] **Step 2: Write the Gradle files**

`android/settings.gradle.kts`:
```kotlin
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "wisp"
include(":app")
```

`android/build.gradle.kts`:
```kotlin
plugins {
    id("com.android.application") version "8.13.1" apply false
    id("org.jetbrains.kotlin.android") version "2.2.20" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.20" apply false
}
```

`android/gradle.properties`:
```properties
org.gradle.jvmargs=-Xmx3g -Dfile.encoding=UTF-8
android.useAndroidX=true
kotlin.code.style=official
android.nonTransitiveRClass=true
```

`android/app/build.gradle.kts`:
```kotlin
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// The ad and tracker hosts are shared with the desktop app: copy them in, never duplicate them.
val sharedAssets = layout.buildDirectory.dir("generated/shared-assets")
val copyShared by tasks.registering(Copy::class) {
    from(rootProject.file("../src/blocked_hosts.txt"))
    into(sharedAssets)
}

android {
    namespace = "app.wisp"
    compileSdk = 36

    defaultConfig {
        applicationId = "app.wisp"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    // Release signing comes from the environment, so the keystore never sits in the repo.
    val ks = System.getenv("WISP_KEYSTORE")
    signingConfigs {
        if (ks != null) {
            create("release") {
                storeFile = file(ks)
                storePassword = System.getenv("WISP_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("WISP_KEY_ALIAS")
                keyPassword = System.getenv("WISP_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (ks != null) signingConfig = signingConfigs.getByName("release")
        }
    }

    buildFeatures { compose = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    sourceSets["main"].assets.srcDir(sharedAssets)
    testOptions { unitTests.isReturnDefaultValues = true }
}

kotlin { compilerOptions { jvmTarget.set(JvmTarget.JVM_17) } }

tasks.named("preBuild") { dependsOn(copyShared) }

dependencies {
    val bom = platform("androidx.compose:compose-bom:2024.09.03")
    implementation(bom)
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-core")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.webkit:webkit:1.14.0")

    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("androidx.test:runner:1.6.2")
}
```

`android/app/proguard-rules.pro`:
```
# Compose, androidx.webkit and AndroidX ship their own consumer rules; nothing extra is needed.
```

`android/.gitignore`:
```
.gradle/
build/
local.properties
*.jks
```

`android/app/src/main/res/values/themes.xml`:
```xml
<resources>
    <style name="Theme.Wisp" parent="android:Theme.Material.NoActionBar">
        <item name="android:windowBackground">@android:color/black</item>
    </style>
</resources>
```

`android/app/src/main/AndroidManifest.xml` (first version; Task 7 completes it):
```xml
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <uses-permission android:name="android.permission.INTERNET" />
    <application
        android:label="wisp"
        android:theme="@style/Theme.Wisp"
        android:usesCleartextTraffic="true">
        <activity
            android:name=".MainActivity"
            android:exported="true"
            android:configChanges="orientation|screenSize|screenLayout|keyboard|keyboardHidden|smallestScreenSize|uiMode|density"
            android:windowSoftInputMode="adjustResize">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>
```

`android/app/src/main/java/app/wisp/MainActivity.kt` (placeholder, replaced in Task 7):
```kotlin
package app.wisp

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.material3.Text

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent { Text("wisp") }
    }
}
```

- [ ] **Step 3: Generate the wrapper with the cached Gradle 9.1.0 and build**

```bash
export JAVA_HOME=$HOME/.local/jdk21 ANDROID_HOME=$HOME/Android/Sdk
cd android && echo "sdk.dir=$ANDROID_HOME" > local.properties
$(ls -d ~/.gradle/wrapper/dists/gradle-9.1.0-all/*/gradle-9.1.0)/bin/gradle wrapper --gradle-version 9.1.0 --distribution-type all
./gradlew :app:assembleDebug :app:testDebugUnitTest
```
Expected: `BUILD SUCCESSFUL`. If AGP 8.13.1 refuses Gradle 9.1.0, rerun the wrapper command with `--gradle-version 8.14.3` and build again.

- [ ] **Step 4: Commit**

```bash
git add android && git commit -m "Start the Android app: Gradle project, JDK and SDK setup"
```

---

### Task 2: Names and addresses

**Files:**
- Create: `android/app/src/main/java/app/wisp/Names.kt`
- Test: `android/app/src/test/java/app/wisp/NamesTest.kt`

**Interfaces:**
- Produces: `fun validName(s: String): Boolean`, `fun initials(n: String): String`, `fun avatarColour(n: String): Long` (ARGB), `fun addressOf(input: String): String?` (null for blank input), `const val HOME = "https://duckduckgo.com"`.

- [ ] **Step 1: Write the failing test**

```kotlin
package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NamesTest {
    @Test fun namesCannotEscapeTheProfileFolder() {
        for (ok in listOf("work", "a-b_2", "X", "x".repeat(64))) assertTrue(ok, validName(ok))
        for (bad in listOf("", "..", "a/b", "a\\b", "a b", "a:b", "é", ".awake", "x".repeat(65))) assertFalse(bad, validName(bad))
    }

    @Test fun initialsMatchTheDesktopSidebar() {
        assertEquals("W", initials("work"))
        assertEquals("SP", initials("side-project"))
        assertEquals("S1", initials("shop-01"))
        assertEquals("S12", initials("shop_012"))
        assertEquals("A0", initials("a-00"))
        assertEquals("Y", initials("y-"))
    }

    @Test fun avatarColoursMatchTheDesktopSidebar() {
        assertEquals(0xFF9A5700, avatarColour("work"))
        assertEquals(0xFFA43B8F, avatarColour("main"))
        assertEquals(0xFF00749E, avatarColour("music"))
        assertEquals(0xFF0B7A58, avatarColour("shop-01"))
        assertEquals(0xFF0F6CBD, avatarColour("a"))
    }

    @Test fun addressesBecomeUrlsOrSearches() {
        assertNull(addressOf("   "))
        assertEquals("https://example.com", addressOf("example.com"))
        assertEquals("http://localhost:3000", addressOf("localhost:3000"))
        assertEquals("https://example.com/x", addressOf("https://example.com/x"))
        assertEquals("about:blank", addressOf("about:blank"))
        assertEquals("https://duckduckgo.com/?q=rust%20lang", addressOf("rust lang"))
        assertEquals("https://duckduckgo.com/?q=hello", addressOf("hello"))
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cd android && ./gradlew :app:testDebugUnitTest --tests app.wisp.NamesTest`
Expected: compile failure, `Unresolved reference: validName`.

- [ ] **Step 3: Implement**

```kotlin
package app.wisp

import java.net.URLEncoder

const val HOME = "https://duckduckgo.com"

/** Profile names double as folder names, so this is also the path guard. Same rule as desktop. */
fun validName(s: String): Boolean =
    s.length in 1..64 && s.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }

/** "work" W, "side-project" SP, "shop-01" S1: the desktop sidebar's rule, so a profile looks the same everywhere. */
fun initials(n: String): String {
    val parts = n.split('-', '_').filter { it.isNotEmpty() }
    val a = parts.getOrNull(0) ?: return n.take(1).uppercase()
    val b = parts.getOrNull(1)
    val second = when {
        b == null -> ""
        b.all { it.isDigit() } -> b.trimStart('0').ifEmpty { "0" }.takeLast(2)
        else -> b.take(1)
    }
    return (a.take(1) + second).uppercase()
}

/** Every colour holds white text at 4.5:1 or better. Same list and hash (FNV-1a) as the desktop sidebar. */
private val AVATAR_COLOURS = longArrayOf(
    0xFF0F6CBD, 0xFF6B4CBA, 0xFFA43B8F, 0xFFC0392B, 0xFF9A5700,
    0xFF0B7A58, 0xFF00749E, 0xFF5B6B00, 0xFF8A4B2D, 0xFF4558D6,
)

fun avatarColour(n: String): Long {
    var h = 0x811C9DC5.toInt()
    for (c in n) h = (h xor c.code) * 16777619
    return AVATAR_COLOURS[(h.toUInt() % AVATAR_COLOURS.size.toUInt()).toInt()]
}

/** What the address box sends to the page: a URL as typed, a host made into https, or a search. */
fun addressOf(input: String): String? {
    val v = input.trim()
    if (v.isEmpty()) return null
    if (v.contains("://") || v.startsWith("about:")) return v
    val localhost = v.startsWith("localhost")
    if (v.any { it.isWhitespace() } || !(v.contains('.') || localhost)) {
        return "$HOME/?q=" + URLEncoder.encode(v, "UTF-8").replace("+", "%20")
    }
    return (if (localhost) "http://" else "https://") + v
}
```

- [ ] **Step 4: Run the test**

Run: `./gradlew :app:testDebugUnitTest --tests app.wisp.NamesTest`
Expected: `BUILD SUCCESSFUL`, 4 tests passed.

- [ ] **Step 5: Commit**

```bash
git add android/app/src && git commit -m "Android: profile names, avatars and the address box rule"
```

---

### Task 3: Ad blocking and lite-mode rules

**Files:**
- Create: `android/app/src/main/java/app/wisp/Rules.kt`
- Test: `android/app/src/test/java/app/wisp/RulesTest.kt`

**Interfaces:**
- Produces: `fun hostOf(url: String): String?`, `class Rules(hostsText: String) { val hosts: List<String>; fun blocked(url: String): Boolean }`, `enum class Kind { Heavy, Script, Other }`, `fun kindOf(url: String, accept: String?): Kind`, `fun liteBlocks(kind: Kind, url: String, page: String): Boolean`.

- [ ] **Step 1: Write the failing test**

```kotlin
package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RulesTest {
    private val rules = Rules("# ads\ndoubleclick.net\n\n  localhost  \n")

    @Test fun commentsAndBlanksAreNotHosts() = assertEquals(listOf("doubleclick.net", "localhost"), rules.hosts)

    @Test fun blocksTheHostAndItsSubdomainsOnly() {
        for (hit in listOf(
            "https://doubleclick.net/x", "https://ad.doubleclick.net/x?y=1", "http://a.b.doubleclick.net:8080/",
            "https://AD.DoubleClick.NET./x", "https://user:pw@doubleclick.net/", "http://localhost:9/hit",
        )) assertTrue(hit, rules.blocked(hit))
        for (miss in listOf(
            "https://notdoubleclick.net/", "https://doubleclick.net.example.com/", "https://example.com/doubleclick.net",
            "https://example.com/?u=https://doubleclick.net/", "https://example.com#doubleclick.net", "about:blank",
            "data:text/html,doubleclick.net", "http://[::1]:9/x",
        )) assertFalse(miss, rules.blocked(miss))
    }

    @Test fun kindsComeFromAcceptHeaderOrExtension() {
        assertEquals(Kind.Heavy, kindOf("https://a.com/x", "image/avif,image/webp,*/*"))
        assertEquals(Kind.Heavy, kindOf("https://a.com/p.JPG?w=1", null))
        assertEquals(Kind.Heavy, kindOf("https://a.com/f.woff2", "*/*"))
        assertEquals(Kind.Heavy, kindOf("https://a.com/v.mp4#t", null))
        assertEquals(Kind.Script, kindOf("https://a.com/app.js?v=2", "*/*"))
        assertEquals(Kind.Other, kindOf("https://a.com/api/data", "application/json"))
        assertEquals(Kind.Other, kindOf("https://a.com/", "text/html"))
    }

    @Test fun liteBlocksHeavyAndOtherSitesScriptsOnly() {
        val page = "https://www.youtube.com/watch?v=1"
        assertTrue(liteBlocks(Kind.Heavy, "https://i.ytimg.com/a.jpg", page))
        assertTrue(liteBlocks(Kind.Heavy, "https://www.youtube.com/a.woff2", page))
        assertFalse(liteBlocks(Kind.Script, "https://www.youtube.com/s/player.js", page))
        assertFalse(liteBlocks(Kind.Script, "https://m.youtube.com/s/x.js", page))
        assertTrue(liteBlocks(Kind.Script, "https://www.googletagmanager.com/gtm.js", page))
        assertFalse(liteBlocks(Kind.Other, "https://anything.example/x", page))
        assertFalse(liteBlocks(Kind.Script, "https://a.example/x.js", "about:blank"))
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `./gradlew :app:testDebugUnitTest --tests app.wisp.RulesTest`
Expected: compile failure, `Unresolved reference: Rules`.

- [ ] **Step 3: Implement**

```kotlin
package app.wisp

/** The host of a URL with a `scheme://` part, lowercased, without port, user or trailing dot. */
fun hostOf(url: String): String? {
    val i = url.indexOf("://")
    if (i < 0) return null
    val authority = url.substring(i + 3).split('/', '?', '#').first()
    val hostPort = authority.substringAfterLast('@')
    val host = if (hostPort.startsWith('[')) hostPort.drop(1).substringBefore(']') else hostPort.substringBefore(':')
    return host.trimEnd('.').lowercase()
}

/** The ad and tracker host list (`src/blocked_hosts.txt`, shared with desktop). Immutable, so any thread may ask. */
class Rules(hostsText: String) {
    val hosts: List<String> = hostsText.lines().map { it.trim() }.filter { it.isNotEmpty() && !it.startsWith("#") }

    /** Whether `url` goes to a listed host or one of its subdomains. */
    fun blocked(url: String): Boolean {
        val host = hostOf(url) ?: return false
        return hosts.any { host == it || (host.endsWith(it) && host[host.length - it.length - 1] == '.') }
    }
}

enum class Kind { Heavy, Script, Other }

private val HEAVY = setOf("png", "jpg", "jpeg", "gif", "webp", "avif", "svg", "ico", "bmp",
    "mp4", "webm", "m4v", "mov", "mp3", "m4a", "ogg", "opus", "wav", "woff", "woff2", "ttf", "otf")

/**
 * WebView does not say what a request is for, so lite mode guesses from the Accept header and the
 * file extension. shortcut: streamed video without an extension (YouTube's videoplayback) reads as
 * Other and is not blocked; upgrade if lite mode must stop such streams.
 */
fun kindOf(url: String, accept: String?): Kind {
    if (accept != null && (accept.startsWith("image/") || accept.startsWith("video/") || accept.startsWith("audio/") || accept.startsWith("font/"))) return Kind.Heavy
    val path = url.substringBefore('#').substringBefore('?').substringAfterLast('/')
    val ext = path.substringAfterLast('.', "").lowercase()
    return when {
        ext in HEAVY -> Kind.Heavy
        ext == "js" || ext == "mjs" -> Kind.Script
        else -> Kind.Other
    }
}

/** Lite mode's rule, as on desktop: heavy resources always, scripts only from another site. */
fun liteBlocks(kind: Kind, url: String, page: String): Boolean = when (kind) {
    Kind.Heavy -> true
    Kind.Other -> false
    Kind.Script -> {
        val a = hostOf(url)
        val b = hostOf(page)
        a != null && b != null && site(a) != site(b)
    }
}

/** A host's site: its last two labels. shortcut: wrong for two-part suffixes like co.uk; use the public suffix list if that matters. */
private fun site(host: String): String {
    val parts = host.split('.')
    return if (parts.size <= 2) host else parts.takeLast(2).joinToString(".")
}
```

- [ ] **Step 4: Run the test**

Run: `./gradlew :app:testDebugUnitTest --tests app.wisp.RulesTest`
Expected: `BUILD SUCCESSFUL`, 4 tests passed.

- [ ] **Step 5: Commit**

```bash
git add android/app/src && git commit -m "Android: ad host and lite-mode rules, ported from desktop with its tests"
```

---

### Task 4: Pool decisions

**Files:**
- Create: `android/app/src/main/java/app/wisp/Pool.kt`
- Test: `android/app/src/test/java/app/wisp/PoolTest.kt`

**Interfaces:**
- Produces: `data class Awake(val name: String, val used: Long, val pinned: Boolean)`, `data class Limits(val maxLive: Int, val floorKb: Long, val freeKb: Long, val avgKb: Long)`, `object Pool { fun toSleep(awake: List<Awake>, active: String?, limits: Limits): List<String>; fun wakeOrder(lastAwake: List<String>, pinned: List<String>): List<String>; fun canWake(limits: Limits, awakeNow: Int): Boolean }`.

- [ ] **Step 1: Write the failing test**

```kotlin
package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PoolTest {
    /** "a b c": awake in order of use, a least recently used; a trailing * pins it. */
    private fun awake(spec: String) = spec.split(' ').filter { it.isNotEmpty() }.mapIndexed { i, s ->
        Awake(s.trimEnd('*'), i.toLong(), s.endsWith('*'))
    }
    private fun limits(maxLive: Int = 0, floorKb: Long = 0, freeKb: Long = 0, avgKb: Long = 0) = Limits(maxLive, floorKb, freeKb, avgKb)

    @Test fun capSleepsLeastRecentlyUsedDownToTheCap() =
        assertEquals(listOf("a", "b"), Pool.toSleep(awake("a b c d"), "d", limits(maxLive = 2)))

    @Test fun capZeroMeansNoCap() = assertEquals(emptyList<String>(), Pool.toSleep(awake("a b c"), null, limits()))

    @Test fun activeAndPinnedAreNeverChosen() =
        assertEquals(listOf("c"), Pool.toSleep(awake("a b* c d"), "a", limits(maxLive = 3)))

    @Test fun floorWithKnownAverageCoversTheDeficitRoundedUp() =
        assertEquals(listOf("a", "b"), Pool.toSleep(awake("a b c d"), "d", limits(floorKb = 1000, freeKb = 700, avgKb = 200)))

    @Test fun floorWithUnknownAverageSleepsOneAtATime() =
        assertEquals(listOf("a"), Pool.toSleep(awake("a b c"), "c", limits(floorKb = 1000, freeKb = 10)))

    @Test fun unknownFreeRamIgnoresTheFloorButNotTheCap() =
        assertEquals(listOf("a"), Pool.toSleep(awake("a b c"), "c", limits(maxLive = 2, floorKb = 1000, freeKb = 0)))

    @Test fun capAndFloorTakeTheLargerNeed() =
        assertEquals(listOf("a", "b"), Pool.toSleep(awake("a b c d"), "d", limits(maxLive = 3, floorKb = 1000, freeKb = 700, avgKb = 200)))

    @Test fun wakeOrderPutsPinnedFirstWithoutDuplicates() =
        assertEquals(listOf("b", "x", "a", "c"), Pool.wakeOrder(listOf("a", "b", "c", "b"), listOf("b", "x")))

    @Test fun canWakeNeedsRoomUnderBothCapAndFloor() {
        assertFalse(Pool.canWake(limits(maxLive = 2), 2))
        assertTrue(Pool.canWake(limits(maxLive = 3), 2))
        assertFalse(Pool.canWake(limits(floorKb = 1000, freeKb = 1100, avgKb = 200), 1))
        assertTrue(Pool.canWake(limits(floorKb = 1000, freeKb = 1300, avgKb = 200), 1))
        assertTrue(Pool.canWake(limits(floorKb = 1000, freeKb = 0), 5))
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `./gradlew :app:testDebugUnitTest --tests app.wisp.PoolTest`
Expected: compile failure, `Unresolved reference: Awake`.

- [ ] **Step 3: Implement**

```kotlin
package app.wisp

/** One awake profile as the pool sees it. `used`: when it was last shown; lowest is least recently used. */
data class Awake(val name: String, val used: Long, val pinned: Boolean)

/**
 * What the pool works within. `maxLive` 0 means no cap. `floorKb`: free RAM to keep, 0 turns it off.
 * `freeKb` 0 means unknown. `avgKb`: RAM of one awake profile, 0 when unknown (Android cannot read
 * the WebView renderer's memory, so it usually is).
 */
data class Limits(val maxLive: Int, val floorKb: Long, val freeKb: Long, val avgKb: Long)

/** Which profiles stay awake. Pure decisions, ported from desktop `src/pool.rs`; see the comments there. */
object Pool {
    /** Profiles to sleep now, least recently used first. Never `active`, never a pinned one. */
    fun toSleep(awake: List<Awake>, active: String?, limits: Limits): List<String> {
        val live = awake.map { it.name }.toSet().size
        val need = maxOf((live - cap(limits)).coerceAtLeast(0), floorNeed(limits))
        return awake.filter { it.name != active && !it.pinned }
            .sortedBy { it.used }
            .distinctBy { it.name }
            .take(need)
            .map { it.name }
    }

    /** Wake order after a restart: pinned first (last-used order, then the rest of the pins), then the rest. */
    fun wakeOrder(lastAwake: List<String>, pinned: List<String>): List<String> =
        (lastAwake.filter { it in pinned } + pinned + lastAwake.filter { it !in pinned }).distinct()

    /** Whether one more may be woken automatically. The newcomer counts at `avgKb`. */
    fun canWake(limits: Limits, awakeNow: Int): Boolean {
        if (awakeNow >= cap(limits)) return false
        return !floorKnown(limits) || (limits.freeKb - limits.avgKb).coerceAtLeast(0) >= limits.floorKb
    }

    private fun cap(l: Limits) = if (l.maxLive == 0) Int.MAX_VALUE else l.maxLive

    /** Unknown free RAM (0) must not read as "no RAM", which would put everything to sleep. */
    private fun floorKnown(l: Limits) = l.floorKb > 0 && l.freeKb > 0

    private fun floorNeed(l: Limits): Int {
        if (!floorKnown(l) || l.freeKb >= l.floorKb) return 0
        if (l.avgKb == 0L) return 1 // freed RAM shows up a moment later: decide again then
        val deficit = l.floorKb - l.freeKb
        return ((deficit + l.avgKb - 1) / l.avgKb).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
    }
}
```

- [ ] **Step 4: Run the test**

Run: `./gradlew :app:testDebugUnitTest --tests app.wisp.PoolTest`
Expected: 9 tests passed.

- [ ] **Step 5: Commit**

```bash
git add android/app/src && git commit -m "Android: pool decisions, ported from desktop with its tests"
```

---

### Task 5: Profiles on disk

**Files:**
- Create: `android/app/src/main/java/app/wisp/Profiles.kt`
- Test: `android/app/src/test/java/app/wisp/ProfilesTest.kt`

**Interfaces:**
- Produces: `class Profiles(val root: File)` with `names(): List<String>`, `exists(name): Boolean`, `create(name)`, `rename(old, new): Boolean`, `delete(name)`, `engineId(name): String` (`w` + 32 hex), `lastUrl(name): String?`, `setLastUrl(name, url)`, `flag(name, flag): Boolean`, `setFlag(name, flag, on)`, `snapshot(name): File`, `lastAwake(): List<String>`, `saveAwake(names)`, `setting(key): Long?`, `setSetting(key, value: Long?)`; constants `Profiles.PINNED = "pinned"`, `Profiles.LITE = "lite"`.

- [ ] **Step 1: Write the failing test**

```kotlin
package app.wisp

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ProfilesTest {
    private val root: File = Files.createTempDirectory("wisp-profiles").toFile()
    private val p = Profiles(root)

    @Test fun listsValidFoldersSortedAndSkipsSettings() {
        p.create("work"); p.create("art")
        File(root, ".awake").writeText("work")
        File(root, "bad name").mkdirs()
        assertEquals(listOf("art", "work"), p.names())
    }

    @Test fun invalidNamesAreRefused() {
        assertFalse(p.rename("work", "../x"))
        assertTrue(runCatching { p.create("../x") }.isFailure)
        assertFalse(File(root.parentFile, "x").exists())
    }

    @Test fun engineIdIsStablePerProfileAndSurvivesRename() {
        p.create("a"); p.create("b")
        val id = p.engineId("a")
        assertTrue(id, Regex("w[0-9a-f]{32}").matches(id))
        assertEquals(id, p.engineId("a"))
        assertNotEquals(id, p.engineId("b"))
        assertTrue(p.rename("a", "z"))
        assertEquals(id, p.engineId("z"))
        assertFalse(p.rename("z", "b"), "renaming onto another profile is refused")
    }

    @Test fun lastUrlKeepsWebAddressesOnly() {
        p.create("a")
        assertNull(p.lastUrl("a"))
        p.setLastUrl("a", "https://example.com/x")
        assertEquals("https://example.com/x", p.lastUrl("a"))
        p.setLastUrl("a", "about:blank")
        assertEquals("https://example.com/x", p.lastUrl("a"))
    }

    @Test fun flagsAwakeListAndSettings() {
        p.create("a"); p.create("b")
        p.setFlag("a", Profiles.PINNED, true)
        assertTrue(p.flag("a", Profiles.PINNED))
        p.setFlag("a", Profiles.PINNED, false)
        assertFalse(p.flag("a", Profiles.PINNED))
        p.saveAwake(listOf("b", "gone", "a"))
        assertEquals(listOf("b", "a"), p.lastAwake())
        assertNull(p.setting("floor_mb"))
        p.setSetting("floor_mb", 900)
        assertEquals(900L, p.setting("floor_mb"))
        p.setSetting("floor_mb", null)
        assertNull(p.setting("floor_mb"))
    }

    @Test fun deleteRemovesTheFolder() {
        p.create("a"); p.delete("a")
        assertFalse(File(root, "a").exists())
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `./gradlew :app:testDebugUnitTest --tests app.wisp.ProfilesTest`
Expected: compile failure, `Unresolved reference: Profiles`.

- [ ] **Step 3: Implement**

```kotlin
package app.wisp

import java.io.File
import java.security.SecureRandom

/** The profiles on disk: one folder each under [root], named by the profile. Same layout as desktop. */
class Profiles(val root: File) {
    companion object {
        const val PINNED = "pinned"
        const val LITE = "lite"
    }

    init { root.mkdirs() }

    private fun dir(name: String): File {
        require(validName(name)) { "Names use letters, digits, - and _ only." }
        return File(root, name)
    }

    fun names(): List<String> =
        root.listFiles()?.filter { it.isDirectory && validName(it.name) }?.map { it.name }?.sorted() ?: emptyList()

    fun exists(name: String) = validName(name) && File(root, name).isDirectory

    fun create(name: String) { dir(name).mkdirs() }

    fun rename(old: String, new: String): Boolean {
        if (!validName(old) || !validName(new) || exists(new) || !exists(old)) return false
        return dir(old).renameTo(dir(new))
    }

    fun delete(name: String) { dir(name).deleteRecursively() }

    /**
     * The name of this profile's WebView data (an androidx.webkit profile): random, made once and
     * kept in the folder, so a rename keeps the logins.
     */
    fun engineId(name: String): String {
        val f = File(dir(name), "engine_id")
        f.takeIf { it.isFile }?.readText()?.trim()?.takeIf { Regex("[0-9a-f]{32}").matches(it) }?.let { return "w$it" }
        val bytes = ByteArray(16).also { SecureRandom().nextBytes(it) }
        val hex = bytes.joinToString("") { "%02x".format(it) }
        dir(name).mkdirs()
        f.writeText(hex)
        return "w$hex"
    }

    fun lastUrl(name: String): String? =
        File(dir(name), "last_url").takeIf { it.isFile }?.readText()?.trim()?.takeIf { it.startsWith("http") }

    fun setLastUrl(name: String, url: String) {
        if (url.startsWith("http") && exists(name)) File(dir(name), "last_url").writeText(url)
    }

    fun flag(name: String, flag: String) = File(dir(name), flag).exists()

    fun setFlag(name: String, flag: String, on: Boolean) {
        val f = File(dir(name), flag)
        if (on) { dir(name).mkdirs(); f.createNewFile() } else f.delete()
    }

    fun snapshot(name: String) = File(dir(name), "snapshot.jpg")

    /** Profiles awake when wisp last stopped, most recently used first. */
    fun lastAwake(): List<String> =
        File(root, ".awake").takeIf { it.isFile }?.readLines()?.map { it.trim() }?.filter { exists(it) } ?: emptyList()

    fun saveAwake(names: List<String>) { File(root, ".awake").writeText(names.joinToString("\n")) }

    fun setting(key: String): Long? = File(root, ".$key").takeIf { it.isFile }?.readText()?.trim()?.toLongOrNull()

    fun setSetting(key: String, value: Long?) {
        val f = File(root, ".$key")
        if (value == null) f.delete() else f.writeText(value.toString())
    }
}
```

- [ ] **Step 4: Run the test**

Run: `./gradlew :app:testDebugUnitTest --tests app.wisp.ProfilesTest`
Expected: 6 tests passed.

- [ ] **Step 5: Commit**

```bash
git add android/app/src && git commit -m "Android: profile folders on disk with stable engine ids"
```

---

### Task 6: Engine and Hub (awake WebViews, memory, crash guard), with an emulator test

**Files:**
- Create: `android/app/src/main/java/app/wisp/Engine.kt`, `android/app/src/main/java/app/wisp/Hub.kt`
- Test: `android/app/src/androidTest/java/app/wisp/TestSite.kt`, `android/app/src/androidTest/java/app/wisp/HubTest.kt`

**Interfaces:**
- Consumes: `Profiles`, `Rules`, `Pool`, `Limits`, `Awake`, `addressOf`, `HOME`.
- Produces:
  - `interface PageEvents` (below), `object Engine { fun supported(): Boolean; fun create(context: Context, profile: String, engineId: String, rules: Rules, lite: Boolean, events: PageEvents): Page }`, `class Page(val view: WebView) { @Volatile var url: String; @Volatile var lite: Boolean }`.
  - `interface HubHost` (implemented by MainActivity in Task 7).
  - `data class HubState(...)` and `class Hub(app: Application, profiles: Profiles, rules: Rules, keeper: Boolean)` with `state: StateFlow<HubState>`, `host: HubHost?`, `open(name)`, `sleep(name)`, `sleepAll()`, `delete(name)`, `rename(old, new)`, `setPinned(name, on)`, `setLite(name, on)`, `go(input)`, `back(): Boolean`, `reload()`, `find(text, forward)`, `mount(frame: FrameLayout)`, `restore()`, `onTrim(level)`, `attachActivity(a)`, `detachActivity()`, `pageOf(name): WebView?`, `dismissMessage()`.

- [ ] **Step 1: Write the emulator test site and the failing test**

`TestSite.kt`:
```kotlin
package app.wisp

import java.net.ServerSocket
import kotlin.concurrent.thread

/**
 * A local site that records every path it is asked for. Each page reports the cookie it arrived
 * with, sets one, and embeds an image from a blocked host (localhost) and an allowed one (127.0.0.1).
 */
class TestSite {
    private val server = ServerSocket(0)
    val port = server.localPort
    val seen: MutableList<String> = java.util.Collections.synchronizedList(mutableListOf())

    init {
        thread(isDaemon = true) {
            while (true) {
                val s = runCatching { server.accept() }.getOrNull() ?: break
                s.use { sock ->
                    val line = sock.getInputStream().bufferedReader().readLine() ?: return@use
                    val path = line.split(' ').getOrElse(1) { "" }
                    val body = if (path.startsWith("/page")) {
                        "<img src='http://localhost:$port/hit'><img src='http://127.0.0.1:$port/control'>" +
                            "<script>new Image().src='/ck?'+encodeURIComponent(document.cookie);" +
                            "document.cookie='who='+location.pathname+';max-age=3600'</script>"
                    } else ""
                    val bytes = body.toByteArray()
                    sock.getOutputStream().write(
                        ("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n").toByteArray() + bytes,
                    )
                    seen.add(path)
                }
            }
        }
    }

    fun page(name: String) = "http://127.0.0.1:$port/page-$name"
    fun count(prefix: String) = synchronized(seen) { seen.count { it.startsWith(prefix) } }
    fun exactly(path: String) = synchronized(seen) { seen.count { it == path } }
}
```

`HubTest.kt`:
```kotlin
package app.wisp

import android.app.Application
import android.os.Build
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class HubTest {
    private val ins = InstrumentationRegistry.getInstrumentation()
    private val app = ins.targetContext.applicationContext as Application
    private val site = TestSite()
    private val root = File(app.cacheDir, "hubtest-" + SystemClock.uptimeMillis())
    private lateinit var hub: Hub

    private fun <T> main(block: () -> T): T { var r: T? = null; ins.runOnMainSync { r = block() }; @Suppress("UNCHECKED_CAST") return r as T }
    private fun waitFor(what: String, ok: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + 20_000
        while (!ok()) {
            check(SystemClock.uptimeMillis() < end) { "timed out waiting for $what; site saw ${site.seen}" }
            SystemClock.sleep(50)
        }
    }

    @Test fun profilesAreIsolatedAdsBlockedAndAKilledRendererOnlySleepsThem() {
        assumeTrue("needs a WebView with multi-profile support", WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE))
        hub = main { Hub(app, Profiles(root), Rules("localhost\n"), keeper = false) }

        // Two profiles load the same site: the second arrives without the first one's cookie.
        main { hub.profiles.create("a"); hub.profiles.setLastUrl("a", site.page("a")); hub.open("a") }
        waitFor("a's page") { site.exactly("/ck?") == 1 }
        main { hub.profiles.create("b"); hub.profiles.setLastUrl("b", site.page("b")); hub.open("b") }
        waitFor("b's page") { site.exactly("/ck?") == 2 }
        waitFor("allowed images") { site.count("/control") == 2 }
        assertEquals("the blocked host was never asked", 0, site.count("/hit"))
        assertEquals(setOf("a", "b"), main { hub.state.value.live })
        assertEquals("b", main { hub.state.value.active })

        // Kill the shared renderer: the app keeps running, the profiles go to sleep with a message.
        if (Build.VERSION.SDK_INT >= 29 && WebViewFeature.isFeatureSupported(WebViewFeature.GET_WEB_VIEW_RENDERER)) {
            main { WebViewCompat.getWebViewRenderProcess(hub.pageOf("b")!!)!!.terminate() }
            waitFor("the profiles to sleep") { main { hub.state.value.live.isEmpty() } }
            assertTrue(main { hub.state.value.message } != null)
        } else {
            main { hub.sleep("a"); hub.sleep("b") }
        }

        // Waking a profile again restores its address and its own cookie; a rename keeps the login.
        main { assertTrue(hub.rename("a", "z")); hub.open("z") }
        waitFor("z to reload with a's cookie") { site.exactly("/ck?who%3D%2Fpage-a") == 1 }
        main { hub.sleepAll(); hub.sleep("z"); hub.delete("z"); hub.delete("b") }
        assertEquals(emptyList<String>(), main { hub.profiles.names() })
    }
}
```

- [ ] **Step 2: Set up the emulator (once) and run the test to see it fail**

```bash
export JAVA_HOME=$HOME/.local/jdk21 ANDROID_HOME=$HOME/Android/Sdk PATH=$HOME/.local/jdk21/bin:$PATH
yes | $ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager --licenses >/dev/null
$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager "emulator" "system-images;android-36;google_apis;x86_64"
echo no | $ANDROID_HOME/cmdline-tools/latest/bin/avdmanager create avd -n wisp36 -k "system-images;android-36;google_apis;x86_64" -d pixel_7
# Start in the background (Bash run_in_background), then:
$ANDROID_HOME/emulator/emulator -avd wisp36 -no-window -no-audio -no-snapshot -gpu swiftshader_indirect -memory 4096
$ANDROID_HOME/platform-tools/adb wait-for-device shell 'while [ "$(getprop sys.boot_completed)" != 1 ]; do sleep 1; done'
$ANDROID_HOME/platform-tools/adb shell dumpsys webviewupdate | grep -i 'version'
cd android && ./gradlew :app:connectedDebugAndroidTest
```
Expected: SDK licences are accepted by the user's own `sdkmanager` (the user approved emulator testing); the test fails to compile with `Unresolved reference: Hub`.

- [ ] **Step 3: Implement the Engine**

`Engine.kt`:
```kotlin
package app.wisp

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.view.View
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.ByteArrayInputStream

/** What a profile's page tells the Hub. All on the main thread. */
interface PageEvents {
    fun onLoading(profile: String, loading: Boolean)
    fun onUrl(profile: String, url: String)
    fun onDied(profile: String, crashed: Boolean)
    fun onExternal(profile: String, uri: Uri)
    fun onFileChooser(profile: String, callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean
    fun onPermission(profile: String, request: PermissionRequest)
    fun onFullscreen(profile: String, view: View?, callback: WebChromeClient.CustomViewCallback?)
    fun onDownload(profile: String, url: String, userAgent: String, contentDisposition: String, mimeType: String)
}

/** One profile's page. `url` and `lite` are read by the request filter on WebView's own thread. */
class Page(val view: WebView) {
    @Volatile var url: String = ""
    @Volatile var lite: Boolean = false
}

object Engine {
    fun supported(): Boolean = WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)

    private fun blockedReply() =
        WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))

    /**
     * A WebView whose cookies, storage and cache belong to the androidx.webkit profile `engineId`
     * alone. `context` should be a MutableContextWrapper (see Hub), so the view outlives activities.
     */
    @SuppressLint("SetJavaScriptEnabled", "RequiresFeature")
    fun create(context: Context, profile: String, engineId: String, rules: Rules, lite: Boolean, events: PageEvents): Page {
        val view = WebView(context)
        WebViewCompat.setProfile(view, engineId) // before anything else uses the view
        val page = Page(view).also { it.lite = lite }
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            mediaPlaybackRequiresUserGesture = true
            setSupportMultipleWindows(false) // window.open and target=_blank load in this page, as on desktop
            loadWithOverviewMode = true
            useWideViewPort = true
            builtInZoomControls = true
            displayZoomControls = false
            mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
        }
        // Keep the renderer's priority up when the page is not on screen, so it keeps running.
        view.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
        view.webViewClient = object : WebViewClient() {
            override fun shouldInterceptRequest(v: WebView, request: WebResourceRequest): WebResourceResponse? {
                if (request.isForMainFrame) return null
                val url = request.url.toString()
                if (rules.blocked(url)) return blockedReply()
                if (page.lite && liteBlocks(kindOf(url, request.requestHeaders["Accept"]), url, page.url)) return blockedReply()
                return null
            }

            override fun onPageStarted(v: WebView, url: String, favicon: Bitmap?) {
                page.url = url
                events.onUrl(profile, url)
                events.onLoading(profile, true)
            }

            override fun onPageFinished(v: WebView, url: String) {
                page.url = url
                events.onUrl(profile, url)
                events.onLoading(profile, false)
            }

            override fun doUpdateVisitedHistory(v: WebView, url: String, isReload: Boolean) {
                page.url = url
                events.onUrl(profile, url)
            }

            override fun shouldOverrideUrlLoading(v: WebView, request: WebResourceRequest): Boolean {
                val scheme = request.url.scheme ?: return false
                if (scheme in setOf("http", "https", "about", "data", "blob", "javascript", "file")) return false
                events.onExternal(profile, request.url) // tel:, mailto:, intent:, app links
                return true
            }

            // The page's engine died (crash or Android freeing memory): never let it take the app down.
            override fun onRenderProcessGone(v: WebView, detail: RenderProcessGoneDetail): Boolean {
                events.onDied(profile, detail.didCrash())
                return true
            }
        }
        view.webChromeClient = object : WebChromeClient() {
            override fun onShowFileChooser(v: WebView, cb: ValueCallback<Array<Uri>>, params: FileChooserParams) =
                events.onFileChooser(profile, cb, params)

            override fun onPermissionRequest(request: PermissionRequest) = events.onPermission(profile, request)
            override fun onShowCustomView(v: View, cb: CustomViewCallback) = events.onFullscreen(profile, v, cb)
            override fun onHideCustomView() = events.onFullscreen(profile, null, null)
        }
        view.setDownloadListener { url, ua, cd, mime, _ -> events.onDownload(profile, url, ua, cd, mime) }
        return page
    }
}
```

- [ ] **Step 4: Implement the Hub**

`Hub.kt`:
```kotlin
package app.wisp

import android.app.Activity
import android.app.ActivityManager
import android.app.Application
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.MutableContextWrapper
import android.graphics.Bitmap
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.core.view.drawToBitmap
import androidx.webkit.ProfileStore
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** The activity's side of things the Hub cannot do alone. */
interface HubHost {
    fun chooseFiles(callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean
    fun askPermission(profile: String, request: PermissionRequest)
    fun showFullscreen(view: View?, callback: WebChromeClient.CustomViewCallback?)
    fun download(profile: String, engineId: String, url: String, userAgent: String, contentDisposition: String, mimeType: String)
    fun openExternal(uri: Uri)
}

data class HubState(
    val all: List<String> = emptyList(),
    val live: Set<String> = emptySet(),
    val active: String? = null,
    val previous: String? = null,
    val sites: Map<String, String> = emptyMap(),
    val loading: Set<String> = emptySet(),
    val pinned: Set<String> = emptySet(),
    val lite: Set<String> = emptySet(),
    val freeMb: Long = 0,
    val floorMb: Long = 0,
    val message: String? = null,
    val snapshots: Long = 0,
    val supported: Boolean = true,
)

/**
 * Every awake profile's page, kept for the life of the process (not of an activity), so pages keep
 * running when the app is closed. Main thread only. `keeper`: start the foreground service.
 */
class Hub(private val app: Application, val profiles: Profiles, private val rules: Rules, private val keeper: Boolean) : PageEvents {
    private class Live(val page: Page, var used: Long) { var loading = true }

    private val main = Handler(Looper.getMainLooper())
    private val context = MutableContextWrapper(app)
    private val live = LinkedHashMap<String, Live>()
    private var active: String? = null
    private var previous: String? = null
    private var tick = 0L
    private var message: String? = null
    private var died = 0
    private var snapshots = 0L
    private var freeKb = 0L
    private var floorKb = 0L
    private val pinned = profiles.names().filter { profiles.flag(it, Profiles.PINNED) }.toMutableSet()
    private val lite = profiles.names().filter { profiles.flag(it, Profiles.LITE) }.toMutableSet()
    private var restored = false
    private val _state = MutableStateFlow(HubState())
    val state: StateFlow<HubState> = _state
    var host: HubHost? = null

    init { measure(); publish() }

    /** Pages show popups (selects, alerts) through their context: point it at the activity while there is one. */
    fun attachActivity(a: Activity) { context.baseContext = a }
    fun detachActivity() { context.baseContext = app }

    fun pageOf(name: String): WebView? = live[name]?.page?.view

    // ---- opening, switching, sleeping ----

    fun open(name: String) {
        if (!Engine.supported()) {
            message = "Update Android System WebView from the Play Store: this one cannot keep profiles apart."
            return publish()
        }
        if (!validName(name)) {
            message = "Names use letters, digits, - and _ only."
            return publish()
        }
        runCatching { wake(name) }.onFailure {
            message = "Could not open $name: ${it.message}"
            return publish()
        }
        show(name)
        evict()
        publish()
    }

    private fun wake(name: String) {
        if (live.containsKey(name)) return
        profiles.create(name)
        val page = Engine.create(context, name, profiles.engineId(name), rules, name in lite, this)
        live[name] = Live(page, 0)
        page.view.loadUrl(profiles.lastUrl(name) ?: HOME)
        keeperUpdate()
    }

    private fun show(name: String) {
        if (active != name) {
            active?.let { snapshot(it) }
            previous = active
            active = name
        }
        live[name]?.used = ++tick
        message = null
        saveAwake()
    }

    /** Put a profile to sleep: its address and a snapshot are kept, its page is destroyed, its login stays. */
    fun sleep(name: String) {
        val l = live[name] ?: return
        l.page.view.url?.let { profiles.setLastUrl(name, it) }
        snapshot(name)
        drop(name)
        publish()
    }

    private fun drop(name: String) {
        val l = live.remove(name) ?: return
        (l.page.view.parent as? ViewGroup)?.removeView(l.page.view)
        l.page.view.destroy()
        if (active == name) active = null
        saveAwake()
        keeperUpdate()
    }

    fun sleepAll() {
        live.keys.filter { it != active && it !in pinned }.forEach { sleep(it) }
    }

    fun delete(name: String) {
        if (!profiles.exists(name)) return
        val id = profiles.engineId(name)
        drop(name)
        if (previous == name) previous = null
        pinned.remove(name); lite.remove(name)
        profiles.delete(name)
        // WebView may still hold the profile for a moment after its last page is destroyed: retry once later.
        if (runCatching { ProfileStore.getInstance().deleteProfile(id) }.isFailure) {
            main.postDelayed({ runCatching { ProfileStore.getInstance().deleteProfile(id) } }, 2000)
        }
        publish()
    }

    fun rename(old: String, new: String): Boolean {
        if (!validName(new) || profiles.exists(new) || !profiles.exists(old)) {
            message = if (validName(new)) "A profile named $new already exists." else "Names use letters, digits, - and _ only."
            publish(); return false
        }
        val wasAwake = live.containsKey(old)
        val wasActive = active == old
        if (wasAwake) sleep(old) // the page's callbacks carry its old name
        profiles.rename(old, new)
        for (set in listOf(pinned, lite)) if (set.remove(old)) set.add(new)
        if (previous == old) previous = new
        if (wasActive) open(new) else if (wasAwake) { runCatching { wake(new) }; publish() } else publish()
        return true
    }

    fun setPinned(name: String, on: Boolean) {
        profiles.setFlag(name, Profiles.PINNED, on)
        if (on) pinned.add(name) else pinned.remove(name)
        if (!on) evict()
        publish()
    }

    fun setLite(name: String, on: Boolean) {
        profiles.setFlag(name, Profiles.LITE, on)
        if (on) lite.add(name) else lite.remove(name)
        live[name]?.page?.let { it.lite = on; it.view.reload() } // applies from the next load
        publish()
    }

    // ---- the page on screen ----

    private fun current(): WebView? = active?.let { live[it]?.page?.view }

    fun go(input: String) { addressOf(input)?.let { current()?.loadUrl(it) } }
    fun reload() { current()?.reload() }
    fun back(): Boolean = current()?.takeIf { it.canGoBack() }?.let { it.goBack(); true } ?: false
    fun find(text: String, forward: Boolean) {
        val v = current() ?: return
        if (forward) v.findAllAsync(text) else v.findNext(false)
    }
    fun findNext(forward: Boolean) { current()?.findNext(forward) }
    fun findClear() { current()?.clearMatches() }

    /** Put the active page, and only it, into `frame`. Called by the browser screen on every state change. */
    fun mount(frame: FrameLayout) {
        val view = current()
        for (i in frame.childCount - 1 downTo 0) {
            val child = frame.getChildAt(i)
            if (child !== view) frame.removeViewAt(i)
        }
        if (view != null && view.parent !== frame) {
            (view.parent as? ViewGroup)?.removeView(view)
            frame.addView(view, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))
        }
    }

    private fun snapshot(name: String) {
        val view = live[name]?.page?.view ?: return
        if (!view.isAttachedToWindow || view.width == 0 || view.height == 0) return
        runCatching {
            val full = view.drawToBitmap(Bitmap.Config.RGB_565)
            val small = Bitmap.createScaledBitmap(full, full.width / 3, full.height / 3, true)
            profiles.snapshot(name).outputStream().use { small.compress(Bitmap.CompressFormat.JPEG, 70, it) }
            snapshots++
        }
    }

    // ---- memory ----

    private fun measure() {
        val am = app.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val mi = ActivityManager.MemoryInfo().also { am.getMemoryInfo(it) }
        freeKb = mi.availMem / 1024
        floorKb = (profiles.setting("floor_mb") ?: (mi.threshold / (1024 * 1024) + 400)) * 1024
    }

    private fun limits() = Limits((profiles.setting("max_live") ?: 0).toInt(), floorKb, freeKb, 0)

    private fun evict() {
        measure()
        val awake = live.map { (n, l) -> Awake(n, l.used, n in pinned) }
        val names = Pool.toSleep(awake, active, limits())
        for (n in names) sleep(n)
        if (names.isNotEmpty()) {
            message = "Low on memory: put ${names.joinToString()} to sleep. Tap a profile to wake it."
            publish()
        }
        main.removeCallbacks(check)
        if (live.isNotEmpty()) main.postDelayed(check, 10_000)
    }

    private val check = Runnable { evict(); publish() }

    /** Android asks for memory back: sleep the least recently used, more the harder it asks. */
    fun onTrim(level: Int) {
        val share = when {
            level >= ComponentCallbacks2.TRIM_MEMORY_COMPLETE -> 2
            level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL -> 2
            level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW -> 4
            else -> return
        }
        val candidates = live.filter { (n, _) -> n != active && n !in pinned }.entries.sortedBy { it.value.used }
        val n = (candidates.size + share - 1) / share
        candidates.take(n).forEach { sleep(it.key) }
        if (n > 0) { message = "Android asked for memory: put $n profiles to sleep."; publish() }
    }

    // ---- start-up ----

    /** Wake the profiles that were awake last time, a few at a time, while RAM allows. Once per process. */
    fun restore() {
        if (restored || !Engine.supported()) return
        restored = true
        val order = Pool.wakeOrder(profiles.lastAwake(), pinned.toList())
        fun next(rest: List<String>) {
            if (rest.isEmpty()) return publish()
            measure()
            if (!Pool.canWake(limits(), live.size)) return publish()
            runCatching { wake(rest.first()) }
            live[rest.first()]?.used = ++tick
            publish()
            main.postDelayed({ next(rest.drop(1)) }, 400)
        }
        next(order)
    }

    private fun saveAwake() = profiles.saveAwake(live.entries.sortedByDescending { it.value.used }.map { it.key })

    // ---- keeper ----

    private fun keeperUpdate() { if (keeper) KeeperService.update(app, live.size) }

    // ---- PageEvents ----

    override fun onLoading(profile: String, loading: Boolean) { live[profile]?.loading = loading; publish() }
    override fun onUrl(profile: String, url: String) {
        if (url.startsWith("http")) profiles.setLastUrl(profile, url)
        publish()
    }

    override fun onDied(profile: String, crashed: Boolean) {
        if (!live.containsKey(profile)) return
        drop(profile)
        died++
        message = (if (crashed) "A page crashed" else "Android stopped pages to free memory") +
            ": $died profile(s) went to sleep. Tap one to reload it."
        main.removeCallbacks(resetDied)
        main.postDelayed(resetDied, 3000)
        publish()
    }

    private val resetDied = Runnable { died = 0 }

    override fun onExternal(profile: String, uri: Uri) { host?.openExternal(uri) }
    override fun onFileChooser(profile: String, callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams) =
        host?.chooseFiles(callback, params) ?: false
    override fun onPermission(profile: String, request: PermissionRequest) {
        val h = host
        if (h == null || profile != active) request.deny() else h.askPermission(profile, request)
    }
    override fun onFullscreen(profile: String, view: View?, callback: WebChromeClient.CustomViewCallback?) {
        if (view == null) host?.showFullscreen(null, null)
        else if (profile == active) host?.showFullscreen(view, callback) ?: callback?.onCustomViewHidden()
        else callback?.onCustomViewHidden()
    }
    override fun onDownload(profile: String, url: String, userAgent: String, contentDisposition: String, mimeType: String) {
        host?.download(profile, profiles.engineId(profile), url, userAgent, contentDisposition, mimeType)
    }

    fun dismissMessage() { message = null; publish() }

    fun setFloorMb(mb: Long?) { profiles.setSetting("floor_mb", mb); evict(); publish() }

    // ---- state for the UI ----

    fun publish() {
        val all = profiles.names()
        _state.value = HubState(
            all = all,
            live = live.keys.toSet(),
            active = active,
            previous = previous,
            sites = live.mapValues { it.value.page.url },
            loading = live.filter { it.value.loading }.keys,
            pinned = pinned.toSet(),
            lite = lite.toSet(),
            freeMb = freeKb / 1024,
            floorMb = floorKb / 1024,
            message = message,
            snapshots = snapshots,
            supported = Engine.supported(),
        )
    }
}
```

- [ ] **Step 5: Add a stub KeeperService so the Hub compiles (Task 7 fills it in)**

`android/app/src/main/java/app/wisp/KeeperService.kt`:
```kotlin
package app.wisp

import android.content.Context

object KeeperService {
    fun update(context: Context, awake: Int) {}
}
```

- [ ] **Step 6: Run the emulator test**

Run: `cd android && ./gradlew :app:connectedDebugAndroidTest`
Expected: `HubTest > profilesAreIsolatedAdsBlockedAndAKilledRendererOnlySleepsThem PASSED`, `BUILD SUCCESSFUL`. If it is skipped by the assumption, the emulator's WebView lacks multi-profile support: report the `dumpsys webviewupdate` version and stop.

- [ ] **Step 7: Commit**

```bash
git add android/app/src && git commit -m "Android: isolated WebView per profile, the Hub, and an emulator test for isolation and crash safety"
```

---

### Task 7: App shell: keeper service, activity, screens

**Files:**
- Create: `android/app/src/main/java/app/wisp/WispApp.kt`, `android/app/src/main/java/app/wisp/ui/Theme.kt`, `android/app/src/main/java/app/wisp/ui/Avatar.kt`, `android/app/src/main/java/app/wisp/ui/BrowserScreen.kt`, `android/app/src/main/java/app/wisp/ui/SwitcherScreen.kt`, `android/app/src/main/res/drawable/ic_stat_wisp.xml`, `android/app/src/main/res/drawable/ic_launcher_foreground.xml`, `android/app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml`
- Modify: `android/app/src/main/java/app/wisp/KeeperService.kt` (replace stub), `android/app/src/main/java/app/wisp/MainActivity.kt` (replace placeholder), `android/app/src/main/AndroidManifest.xml`

**Interfaces:**
- Consumes: `Hub`, `HubState`, `HubHost`, `initials`, `avatarColour`, `hostOf`.
- Produces: the installable app. `WispApp.hub: Hub`.

- [ ] **Step 1: Manifest**

```xml
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <uses-permission android:name="android.permission.INTERNET" />
    <uses-permission android:name="android.permission.POST_NOTIFICATIONS" />
    <uses-permission android:name="android.permission.FOREGROUND_SERVICE" />
    <uses-permission android:name="android.permission.FOREGROUND_SERVICE_SPECIAL_USE" />
    <uses-permission android:name="android.permission.WAKE_LOCK" />
    <uses-permission android:name="android.permission.REQUEST_IGNORE_BATTERY_OPTIMIZATIONS" />
    <uses-permission android:name="android.permission.CAMERA" />
    <uses-permission android:name="android.permission.RECORD_AUDIO" />
    <uses-permission android:name="android.permission.MODIFY_AUDIO_SETTINGS" />
    <uses-permission android:name="android.permission.WRITE_EXTERNAL_STORAGE" android:maxSdkVersion="28" />

    <application
        android:name=".WispApp"
        android:label="wisp"
        android:icon="@mipmap/ic_launcher"
        android:roundIcon="@mipmap/ic_launcher"
        android:theme="@style/Theme.Wisp"
        android:largeHeap="true"
        android:usesCleartextTraffic="true">
        <activity
            android:name=".MainActivity"
            android:exported="true"
            android:launchMode="singleTask"
            android:configChanges="orientation|screenSize|screenLayout|keyboard|keyboardHidden|smallestScreenSize|uiMode|density"
            android:windowSoftInputMode="adjustResize">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
        <service
            android:name=".KeeperService"
            android:exported="false"
            android:foregroundServiceType="specialUse">
            <property
                android:name="android.app.PROPERTY_SPECIAL_USE_FGS_SUBTYPE"
                android:value="Keeps the user's open web pages running while the app is in the background" />
        </service>
    </application>
</manifest>
```

- [ ] **Step 2: Icons**

`res/drawable/ic_launcher_foreground.xml`:
```xml
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp" android:height="108dp" android:viewportWidth="108" android:viewportHeight="108">
    <path android:fillColor="#FFFFFF"
        android:pathData="M54,30c-13.3,0 -24,10.7 -24,24c0,8.2 4.1,15.4 10.4,19.8c-1.6,-3.3 -2.4,-6.9 -2.4,-10.8c0,-12.7 10.3,-23 23,-23c4.6,0 8.9,1.4 12.5,3.7C69.4,35.4 62.2,30 54,30zM60,48c-7.7,0 -14,6.3 -14,14s6.3,14 14,14c3.3,0 6.3,-1.1 8.6,-3c-1.1,0.2 -2.2,0.3 -3.4,0.3c-8.3,0 -15,-6.7 -15,-15c0,-3.6 1.3,-6.9 3.4,-9.5C62.5,48.3 61.3,48 60,48z" />
</vector>
```

`res/mipmap-anydpi-v26/ic_launcher.xml`:
```xml
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@color/wisp_blue" />
    <foreground android:drawable="@drawable/ic_launcher_foreground" />
</adaptive-icon>
```

`res/values/colors.xml`:
```xml
<resources><color name="wisp_blue">#005FB8</color></resources>
```

`res/drawable/ic_stat_wisp.xml` (notification icon, white on transparent):
```xml
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="24dp" android:height="24dp" android:viewportWidth="108" android:viewportHeight="108">
    <path android:fillColor="#FFFFFF"
        android:pathData="M54,30c-13.3,0 -24,10.7 -24,24c0,8.2 4.1,15.4 10.4,19.8c-1.6,-3.3 -2.4,-6.9 -2.4,-10.8c0,-12.7 10.3,-23 23,-23c4.6,0 8.9,1.4 12.5,3.7C69.4,35.4 62.2,30 54,30zM60,48c-7.7,0 -14,6.3 -14,14s6.3,14 14,14c3.3,0 6.3,-1.1 8.6,-3c-1.1,0.2 -2.2,0.3 -3.4,0.3c-8.3,0 -15,-6.7 -15,-15c0,-3.6 1.3,-6.9 3.4,-9.5C62.5,48.3 61.3,48 60,48z" />
</vector>
```

- [ ] **Step 3: Application and keeper service**

`WispApp.kt`:
```kotlin
package app.wisp

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import java.io.File

class WispApp : Application() {
    lateinit var hub: Hub
        private set

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(KeeperService.CHANNEL, "Running profiles", NotificationManager.IMPORTANCE_LOW),
        )
        val hosts = assets.open("blocked_hosts.txt").bufferedReader().use { it.readText() }
        hub = Hub(this, Profiles(File(filesDir, "profiles")), Rules(hosts), keeper = true)
    }

    @Deprecated("Still delivered on every supported Android version")
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        hub.onTrim(level)
    }
}
```

`KeeperService.kt` (replaces the stub):
```kotlin
package app.wisp

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat

/**
 * Keeps wisp's process, and so every awake page, running while the app is closed or the screen is
 * off: a foreground service with a notification and a partial wake lock. Runs only while at least
 * one profile is awake. The wake lock costs battery; "Sleep all" in the notification stops it.
 */
class KeeperService : Service() {
    companion object {
        const val CHANNEL = "running"
        private const val ID = 1
        private const val SLEEP_ALL = "app.wisp.SLEEP_ALL"
        private const val AWAKE = "awake"

        fun update(context: Context, awake: Int) {
            val intent = Intent(context, KeeperService::class.java).putExtra(AWAKE, awake)
            if (awake == 0) { context.stopService(intent); return }
            runCatching { context.startForegroundService(intent) } // refused while wisp is in the background: the running one stays
        }
    }

    private var wake: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val hub = (application as WispApp).hub
        if (intent?.action == SLEEP_ALL) { hub.sleepAll(); hub.active()?.let { hub.sleep(it) } }
        val awake = hub.state.value.live.size
        if (awake == 0) { stopSelf(); return START_NOT_STICKY }
        val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
        ServiceCompat.startForeground(this, ID, notification(awake), type)
        if (wake == null) {
            wake = (getSystemService(POWER_SERVICE) as PowerManager)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "wisp:keeper").apply { setReferenceCounted(false); acquire() }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() { wake?.release(); wake = null; super.onDestroy() }

    private fun notification(awake: Int): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val sleep = PendingIntent.getService(
            this, 1, Intent(this, KeeperService::class.java).setAction(SLEEP_ALL), PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_wisp)
            .setContentTitle("wisp: $awake profile${if (awake == 1) "" else "s"} running")
            .setContentText("Pages keep running in the background. Tap to open.")
            .setContentIntent(open)
            .addAction(0, "Sleep all", sleep)
            .setOngoing(true)
            .setSilent(true)
            .build()
    }
}
```

Add to `Hub.kt` (used by the service):
```kotlin
    fun active(): String? = active
```

- [ ] **Step 4: Theme and avatar**

`ui/Theme.kt`:
```kotlin
package app.wisp.ui

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext

@Composable
fun WispTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val ctx = LocalContext.current
    val scheme = when {
        Build.VERSION.SDK_INT >= 31 -> if (dark) dynamicDarkColorScheme(ctx) else dynamicLightColorScheme(ctx)
        dark -> darkColorScheme(primary = Color(0xFF4CC2FF), onPrimary = Color.Black)
        else -> lightColorScheme(primary = Color(0xFF005FB8), onPrimary = Color.White)
    }
    MaterialTheme(colorScheme = scheme, content = content)
}
```

`ui/Avatar.kt`:
```kotlin
package app.wisp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.wisp.avatarColour
import app.wisp.initials

/** A profile's colour and initials, as on desktop. Asleep profiles go grey. */
@Composable
fun Avatar(name: String, awake: Boolean, size: Dp = 28.dp) {
    val bg = if (awake) Color(avatarColour(name)) else MaterialTheme.colorScheme.surfaceVariant
    val fg = if (awake) Color.White else MaterialTheme.colorScheme.onSurfaceVariant
    Box(Modifier.size(size).background(bg, CircleShape), contentAlignment = Alignment.Center) {
        Text(initials(name), color = fg, fontSize = (size.value * 0.4f).sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
}
```

- [ ] **Step 5: Browser screen**

`ui/BrowserScreen.kt`:
```kotlin
package app.wisp.ui

import android.widget.FrameLayout
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import app.wisp.Hub
import app.wisp.HubState
import app.wisp.hostOf

@Composable
fun BrowserScreen(hub: Hub, s: HubState, onSwitcher: () -> Unit, onBattery: () -> Unit) {
    var editing by remember { mutableStateOf(false) }
    var finding by remember { mutableStateOf(false) }
    val active = s.active
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().imePadding()) {
        if (finding) FindBar(hub) { finding = false; hub.findClear() }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            AndroidView(factory = { FrameLayout(it) }, update = { frame -> hub.mount(frame); s.active }, modifier = Modifier.fillMaxSize())
        }
        if (active != null && active in s.loading) LinearProgressIndicator(Modifier.fillMaxWidth().height(2.dp))
        Row(
            Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = { hub.back() }, enabled = active != null) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
            if (editing && active != null) {
                Address(s.sites[active].orEmpty(), onGo = { hub.go(it); editing = false }, onCancel = { editing = false }, modifier = Modifier.weight(1f))
            } else {
                Surface(
                    onClick = { if (active != null) editing = true else onSwitcher() },
                    shape = RoundedCornerShape(20.dp),
                    color = MaterialTheme.colorScheme.surfaceVariant,
                    modifier = Modifier.weight(1f).height(40.dp),
                ) {
                    Row(Modifier.padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        if (active != null) Avatar(active, awake = true, size = 24.dp)
                        Spacer(Modifier.width(8.dp))
                        Text(
                            active?.let { hostOf(s.sites[it].orEmpty())?.removePrefix("www.") ?: it } ?: "Choose a profile",
                            maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
            // The switcher button shows how many profiles are awake, like a browser's tab count.
            Surface(
                onClick = onSwitcher,
                shape = RoundedCornerShape(6.dp),
                border = BorderStroke(2.dp, MaterialTheme.colorScheme.onSurface),
                color = Color.Transparent,
                modifier = Modifier.padding(horizontal = 10.dp).size(26.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Text(if (s.live.size > 99) ":D" else s.live.size.toString(), fontWeight = FontWeight.Bold, style = MaterialTheme.typography.labelMedium)
                }
            }
            Menu(hub, s, onFind = { finding = true }, onBattery = onBattery)
        }
    }
}

@Composable
private fun Address(start: String, onGo: (String) -> Unit, onCancel: () -> Unit, modifier: Modifier) {
    var text by remember { mutableStateOf(start) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    TextField(
        value = text, onValueChange = { text = it }, singleLine = true,
        placeholder = { Text("Search or type address") },
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = { onGo(text) }),
        trailingIcon = { IconButton(onClick = onCancel) { Icon(Icons.Filled.Close, "Cancel") } },
        shape = RoundedCornerShape(20.dp),
        colors = TextFieldDefaults.colors(focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent),
        modifier = modifier.focusRequester(focus),
    )
}

@Composable
private fun Menu(hub: Hub, s: HubState, onFind: () -> Unit, onBattery: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    val active = s.active
    Box {
        IconButton(onClick = { open = true }) { Icon(Icons.Filled.MoreVert, "Menu") }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            fun item(label: String, enabled: Boolean = active != null, action: () -> Unit) =
                @Composable { DropdownMenuItem(text = { Text(label) }, enabled = enabled, onClick = { open = false; action() }) }
            item("Reload") { hub.reload() }()
            item("Find in page") { onFind() }()
            if (active != null) {
                item(if (active in s.pinned) "Unpin (may sleep when RAM is low)" else "Pin (never sleeps on its own)") { hub.setPinned(active, active !in s.pinned) }()
                item(if (active in s.lite) "Lite mode: off" else "Lite mode: on (no images, video, fonts)") { hub.setLite(active, active !in s.lite) }()
                item("Put to sleep") { hub.sleep(active) }()
            }
            item("Keep running with screen off", enabled = true) { onBattery() }()
            item(if (s.floorMb > 0) "Keep ${s.floorMb} MB free (tap to keep more)" else "Keep RAM free", enabled = true) {
                // Cycles 400 MB steps over the threshold: more free RAM means fewer profiles awake.
                hub.setFloorMb(((s.floorMb / 400) + 1) * 400 % 4000 + 400)
            }()
        }
    }
}

@Composable
private fun FindBar(hub: Hub, onClose: () -> Unit) {
    var text by remember { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        TextField(
            value = text, onValueChange = { text = it; hub.find(it, true) }, singleLine = true,
            placeholder = { Text("Find in page") },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { hub.findNext(true) }),
            modifier = Modifier.weight(1f).focusRequester(focus),
        )
        IconButton(onClick = { hub.findNext(false) }) { Icon(Icons.Filled.KeyboardArrowUp, "Previous match") }
        IconButton(onClick = { hub.findNext(true) }) { Icon(Icons.Filled.KeyboardArrowDown, "Next match") }
        IconButton(onClick = onClose) { Icon(Icons.Filled.Close, "Close find") }
    }
}
```

- [ ] **Step 6: Switcher screen**

`ui/SwitcherScreen.kt`:
```kotlin
package app.wisp.ui

import android.graphics.BitmapFactory
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.wisp.Hub
import app.wisp.HubState
import app.wisp.avatarColour
import app.wisp.hostOf
import app.wisp.initials
import app.wisp.validName
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
fun SwitcherScreen(hub: Hub, s: HubState, onOpen: (String) -> Unit, onClose: (() -> Unit)?) {
    var query by remember { mutableStateOf("") }
    val q = query.trim().lowercase()
    fun site(n: String) = hostOf(s.sites[n].orEmpty())?.removePrefix("www.").orEmpty()
    val hits = s.all.filter { it.lowercase().contains(q) || (q.isNotEmpty() && site(it).contains(q)) }
    val awake = hits.filter { it in s.live }
    val asleep = hits.filter { it !in s.live }
    val raw = query.trim()
    fun submit() {
        val target = when {
            raw in s.all -> raw
            awake.isNotEmpty() -> awake.first()
            asleep.isNotEmpty() -> asleep.first()
            validName(raw) -> raw
            else -> return
        }
        query = ""
        onOpen(target)
    }

    Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).statusBarsPadding().navigationBarsPadding().imePadding()) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(if (s.all.isEmpty()) "Welcome to wisp" else "Profiles", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
                Text(
                    "${s.live.size} awake" + (if (s.freeMb > 0) " · ${mb(s.freeMb)} free" else ""),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (s.live.size > 1) TextButton(onClick = { hub.sleepAll() }) { Text("Sleep all") }
            if (onClose != null) IconButton(onClick = onClose) { Icon(Icons.Filled.Close, "Back to the page") }
        }
        if (!s.supported) Banner("This phone's Android System WebView cannot keep profiles apart. Update it from the Play Store, then reopen wisp.", null)
        s.message?.let { Banner(it) { hub.dismissMessage() } }
        OutlinedTextField(
            value = query, onValueChange = { query = it }, singleLine = true,
            placeholder = { Text("Find or create profile") },
            leadingIcon = { Icon(Icons.Filled.Search, null) },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go),
            keyboardActions = KeyboardActions(onGo = { submit() }),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
        )
        LazyVerticalGrid(
            columns = GridCells.Adaptive(150.dp),
            contentPadding = PaddingValues(12.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
            modifier = Modifier.weight(1f),
        ) {
            if (raw.isNotEmpty() && raw !in s.all) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    if (validName(raw)) {
                        Card(onClick = { query = ""; onOpen(raw) }, modifier = Modifier.fillMaxWidth()) {
                            Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically) {
                                Icon(Icons.Filled.Add, null)
                                Spacer(Modifier.width(10.dp))
                                Text("Create “$raw”", fontWeight = FontWeight.SemiBold)
                            }
                        }
                    } else {
                        Text("Names use letters, digits, - and _ only, up to 64 characters.", style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
            if (awake.isNotEmpty()) item(span = { GridItemSpan(maxLineSpan) }) { Heading("Awake", awake.size) }
            items(awake, key = { "a-$it" }) { n -> ProfileCard(hub, s, n, site(n), onOpen) }
            if (asleep.isNotEmpty()) item(span = { GridItemSpan(maxLineSpan) }) { Heading("Asleep", asleep.size) }
            items(asleep, key = { "s-$it" }) { n -> ProfileCard(hub, s, n, "", onOpen) }
            if (s.all.isEmpty() && raw.isEmpty()) item(span = { GridItemSpan(maxLineSpan) }) {
                Text(
                    "A profile is a browser of its own: its own logins, cookies and history. Type a name above, like work or personal, and press Go.",
                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(4.dp),
                )
            }
        }
    }
}

private fun mb(n: Long) = if (n < 1000) "$n MB" else "%.1f GB".format(n / 1024.0)

@Composable
private fun Heading(title: String, count: Int) {
    Row(Modifier.padding(top = 6.dp, start = 2.dp)) {
        Text(title, style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
        Text(" $count", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun Banner(text: String, onDismiss: (() -> Unit)?) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
    ) {
        Row(Modifier.padding(start = 14.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(text, style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
            if (onDismiss != null) IconButton(onClick = onDismiss) { Icon(Icons.Filled.Close, "Dismiss") }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
private fun ProfileCard(hub: Hub, s: HubState, n: String, site: String, onOpen: (String) -> Unit) {
    val awake = n in s.live
    var menu by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    val swipe = rememberSwipeToDismissBoxState(confirmValueChange = { v ->
        if (v != SwipeToDismissBoxValue.Settled && awake) hub.sleep(n)
        false // the card stays; it moves to Asleep
    })
    val snap by produceState<ImageBitmap?>(null, n, s.snapshots) {
        value = withContext(Dispatchers.IO) {
            hub.profiles.snapshot(n).takeIf { it.isFile }?.let { BitmapFactory.decodeFile(it.path)?.asImageBitmap() }
        }
    }
    SwipeToDismissBox(state = swipe, backgroundContent = {}, enableDismissFromStartToEnd = awake, enableDismissFromEndToStart = awake) {
        Card(
            border = if (n == s.active) BorderStroke(2.dp, MaterialTheme.colorScheme.primary) else null,
            modifier = Modifier.fillMaxWidth().combinedClickable(onClick = { onOpen(n) }, onLongClick = { menu = true }),
        ) {
            Box(Modifier.fillMaxWidth().aspectRatio(0.8f)) {
                val img = snap
                if (img != null) {
                    Image(img, null, contentScale = ContentScale.Crop, alignment = Alignment.TopCenter, modifier = Modifier.fillMaxSize())
                } else {
                    val c = Color(avatarColour(n))
                    Box(
                        Modifier.fillMaxSize().background(Brush.verticalGradient(listOf(c.copy(alpha = .55f), c.copy(alpha = .2f)))),
                        contentAlignment = Alignment.Center,
                    ) { Text(initials(n), fontSize = 34.sp, fontWeight = FontWeight.Bold, color = Color.White) }
                }
                if (n in s.pinned || n in s.lite) {
                    Text(
                        listOfNotNull("PIN".takeIf { n in s.pinned }, "LITE".takeIf { n in s.lite }).joinToString(" · "),
                        style = MaterialTheme.typography.labelSmall, color = Color.White,
                        modifier = Modifier.align(Alignment.TopEnd).padding(6.dp).background(Color(0x99000000), RoundedCornerShape(4.dp)).padding(horizontal = 5.dp, vertical = 1.dp),
                    )
                }
            }
            Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
                Avatar(n, awake, 26.dp)
                Spacer(Modifier.width(8.dp))
                Column(Modifier.weight(1f)) {
                    Text(n, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = if (n == s.active) FontWeight.Bold else FontWeight.Medium)
                    if (site.isNotEmpty()) Text(site, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if (awake) Box(Modifier.size(8.dp).background(if (n in s.loading) MaterialTheme.colorScheme.tertiary else Color(0xFF2EB872), CircleShape))
            }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                DropdownMenuItem(text = { Text(if (n in s.pinned) "Unpin" else "Pin") }, onClick = { menu = false; hub.setPinned(n, n !in s.pinned) })
                DropdownMenuItem(text = { Text(if (n in s.lite) "Lite mode off" else "Lite mode on") }, onClick = { menu = false; hub.setLite(n, n !in s.lite) })
                if (awake) DropdownMenuItem(text = { Text("Put to sleep") }, onClick = { menu = false; hub.sleep(n) })
                DropdownMenuItem(text = { Text("Rename") }, onClick = { menu = false; renaming = true })
                DropdownMenuItem(text = { Text("Delete", color = MaterialTheme.colorScheme.error) }, onClick = { menu = false; deleting = true })
            }
        }
    }
    if (renaming) {
        var name by remember { mutableStateOf(n) }
        AlertDialog(
            onDismissRequest = { renaming = false },
            title = { Text("Rename $n") },
            text = { OutlinedTextField(value = name, onValueChange = { name = it }, singleLine = true, isError = !validName(name.trim())) },
            confirmButton = { TextButton(enabled = validName(name.trim()), onClick = { renaming = false; if (name.trim() != n) hub.rename(n, name.trim()) }) { Text("Rename") } },
            dismissButton = { TextButton(onClick = { renaming = false }) { Text("Cancel") } },
        )
    }
    if (deleting) {
        AlertDialog(
            onDismissRequest = { deleting = false },
            title = { Text("Delete $n?") },
            text = { Text("Its logins, cookies and saved data go with it. This cannot be undone.") },
            confirmButton = { TextButton(onClick = { deleting = false; hub.delete(n) }) { Text("Delete", color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton(onClick = { deleting = false }) { Text("Keep") } },
        )
    }
}
```

- [ ] **Step 7: Main activity**

`MainActivity.kt` (replaces the placeholder):
```kotlin
package app.wisp

import android.Manifest
import android.annotation.SuppressLint
import android.app.AlertDialog
import android.app.DownloadManager
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.PowerManager
import android.provider.Settings
import android.view.View
import android.webkit.PermissionRequest
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.addCallback
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.webkit.ProfileStore
import app.wisp.ui.BrowserScreen
import app.wisp.ui.SwitcherScreen
import app.wisp.ui.WispTheme

class MainActivity : ComponentActivity(), HubHost {
    private val hub get() = (application as WispApp).hub
    private var switcher by mutableStateOf(false)
    private var fullscreen by mutableStateOf<Pair<View, WebChromeClient.CustomViewCallback?>?>(null)

    private var files: ValueCallback<Array<Uri>>? = null
    private val pickFiles = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        files?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(r.resultCode, r.data))
        files = null
    }

    private var pending: PermissionRequest? = null
    private val askAndroid = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { _ -> grantWhatAndroidAllows() }
    private val askNotify = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        hub.attachActivity(this)
        hub.host = this
        if (Build.VERSION.SDK_INT >= 33 && ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            askNotify.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
        hub.restore()
        onBackPressedDispatcher.addCallback(this) {
            val s = hub.state.value
            when {
                fullscreen != null -> showFullscreen(null, null)
                switcher && s.active != null -> switcher = false
                s.active != null && !switcher && hub.back() -> {}
                s.active != null && !switcher -> switcher = true
                else -> moveTaskToBack(true) // pages keep running; do not finish the activity
            }
        }
        setContent {
            WispTheme {
                val s by hub.state.collectAsState()
                Box(Modifier.fillMaxSize()) {
                    BrowserScreen(hub, s, onSwitcher = { switcher = true }, onBattery = ::askBattery)
                    if (switcher || s.active == null) {
                        SwitcherScreen(hub, s, onOpen = { hub.open(it); switcher = false }, onClose = if (s.active != null) ({ switcher = false }) else null)
                    }
                    fullscreen?.let { (v, _) -> AndroidView({ v }, Modifier.fillMaxSize().background(Color.Black)) }
                }
            }
        }
    }

    override fun onDestroy() {
        if (hub.host === this) hub.host = null
        hub.detachActivity()
        super.onDestroy()
    }

    // ---- HubHost ----

    override fun chooseFiles(callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean {
        files?.onReceiveValue(null)
        files = callback
        return try { pickFiles.launch(params.createIntent()); true } catch (_: ActivityNotFoundException) { files = null; false }
    }

    override fun askPermission(profile: String, request: PermissionRequest) {
        val wants = request.resources.mapNotNull { label(it) }.distinct()
        if (wants.isEmpty()) return request.deny()
        AlertDialog.Builder(this)
            .setTitle("${request.origin.host} wants your ${wants.joinToString(" and ")}")
            .setMessage("Only in the profile $profile, while this page is open.")
            .setPositiveButton("Allow") { _, _ ->
                pending?.deny()
                pending = request
                val android = request.resources.mapNotNull { androidPermission(it) }.toTypedArray()
                if (android.isEmpty()) grantWhatAndroidAllows() else askAndroid.launch(android)
            }
            .setNegativeButton("Block") { _, _ -> request.deny() }
            .setOnCancelListener { request.deny() }
            .show()
    }

    private fun label(resource: String) = when (resource) {
        PermissionRequest.RESOURCE_VIDEO_CAPTURE -> "camera"
        PermissionRequest.RESOURCE_AUDIO_CAPTURE -> "microphone"
        PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID -> "protected video playback"
        else -> null
    }

    private fun androidPermission(resource: String) = when (resource) {
        PermissionRequest.RESOURCE_VIDEO_CAPTURE -> Manifest.permission.CAMERA
        PermissionRequest.RESOURCE_AUDIO_CAPTURE -> Manifest.permission.RECORD_AUDIO
        else -> null
    }

    private fun grantWhatAndroidAllows() {
        val request = pending ?: return
        pending = null
        val ok = request.resources.filter { r ->
            label(r) != null && androidPermission(r)?.let { ContextCompat.checkSelfPermission(this, it) == PackageManager.PERMISSION_GRANTED } ?: true
        }
        if (ok.isEmpty()) request.deny() else request.grant(ok.toTypedArray())
    }

    override fun showFullscreen(view: View?, callback: WebChromeClient.CustomViewCallback?) {
        if (view == null) { fullscreen?.second?.onCustomViewHidden(); fullscreen = null } else fullscreen = view to callback
    }

    @SuppressLint("RequiresFeature")
    override fun download(profile: String, engineId: String, url: String, userAgent: String, contentDisposition: String, mimeType: String) {
        if (!url.startsWith("http")) {
            Toast.makeText(this, "This kind of download is not supported yet.", Toast.LENGTH_LONG).show()
            return
        }
        val name = URLUtil.guessFileName(url, contentDisposition, mimeType)
        val cookies = runCatching { ProfileStore.getInstance().getProfile(engineId)?.cookieManager?.getCookie(url) }.getOrNull()
        val request = DownloadManager.Request(Uri.parse(url))
            .setMimeType(mimeType)
            .addRequestHeader("User-Agent", userAgent)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
            .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name)
        if (cookies != null) request.addRequestHeader("Cookie", cookies)
        getSystemService(DownloadManager::class.java).enqueue(request)
        Toast.makeText(this, "Downloading $name", Toast.LENGTH_SHORT).show()
    }

    override fun openExternal(uri: Uri) {
        try { startActivity(Intent(Intent.ACTION_VIEW, uri)) } catch (_: ActivityNotFoundException) {
            Toast.makeText(this, "No app can open this link.", Toast.LENGTH_SHORT).show()
        }
    }

    /** Ask Android to let wisp run without battery limits, so pages keep running with the screen off. */
    @SuppressLint("BatteryLife")
    private fun askBattery() {
        val pm = getSystemService(PowerManager::class.java)
        if (pm.isIgnoringBatteryOptimizations(packageName)) {
            Toast.makeText(this, "wisp already runs without battery limits.", Toast.LENGTH_SHORT).show()
            return
        }
        startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName")))
    }
}
```

- [ ] **Step 8: Build, run all tests, and try the app on the emulator**

```bash
cd android && ./gradlew :app:testDebugUnitTest :app:assembleDebug :app:connectedDebugAndroidTest
$ANDROID_HOME/platform-tools/adb install -r app/build/outputs/apk/debug/app-debug.apk
$ANDROID_HOME/platform-tools/adb shell am start -n app.wisp/.MainActivity
$ANDROID_HOME/platform-tools/adb exec-out screencap -p > /tmp/claude-1000/-home-yash/f747ed3e-e199-4b42-8f00-8c3553ede0d1/scratchpad/wisp-android-1.png
```
Expected: unit tests and `HubTest` pass; the screenshot shows the welcome switcher. Then drive it with `adb shell input text work` + `adb shell input keyevent 66`, open a second profile, open the switcher, and screenshot again: two cards, both awake, the notification "wisp: 2 profiles running" in `adb shell dumpsys notification | grep wisp`.

- [ ] **Step 9: Commit**

```bash
git add android && git commit -m "Android: browser and switcher screens, keeper service, downloads, uploads, permissions"
```

---

### Task 8: Stress run, release APK, GitHub release

**Files:**
- Create: `scripts/build-android.sh`
- Modify: `README.md` (Android section)

- [ ] **Step 1: Stress run on the emulator**

Open profiles one after another on `https://www.youtube.com/watch?v=dQw4w9WgXcQ` with `adb shell` input until the pool starts putting profiles to sleep; record how many stayed awake, `adb shell dumpsys meminfo app.wisp` totals, and confirm the app process never died (`adb shell pidof app.wisp` unchanged). Kill the renderer once with `adb shell am crash`-free method: `adb shell pkill -f sandboxed_process` (renderer) and confirm the switcher shows the "went to sleep" message.

- [ ] **Step 2: Release signing key (outside the repo) and build script**

```bash
mkdir -p ~/.config/wisp && umask 077
PASS=$(head -c 24 /dev/urandom | base64 | tr -d '/+=' | head -c 32)
printf 'WISP_KEYSTORE=%s\nWISP_KEYSTORE_PASSWORD=%s\nWISP_KEY_ALIAS=wisp\n' "$HOME/.config/wisp/release.jks" "$PASS" > ~/.config/wisp/signing.env
$HOME/.local/jdk21/bin/keytool -genkeypair -keystore ~/.config/wisp/release.jks -alias wisp -keyalg RSA -keysize 3072 -validity 10000 -storepass "$PASS" -dname "CN=wisp"
```

`scripts/build-android.sh`:
```bash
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
```

- [ ] **Step 3: Build, install the release APK on the emulator, smoke test it**

```bash
chmod +x scripts/build-android.sh && scripts/build-android.sh
$ANDROID_HOME/platform-tools/adb install -r dist/wisp-android.apk && $ANDROID_HOME/platform-tools/adb shell am start -n app.wisp/.MainActivity
```
Expected: the app opens (R8 did not break anything).

- [ ] **Step 4: README, commit, push, release**

Add an "Android" section to `README.md`: install from the release, what keeps running, the battery note, the WebView update note, `scripts/build-android.sh`. Then:

```bash
git add scripts/build-android.sh README.md && git commit -m "Android: release build script and README"
git push
gh release create android-0.1.0 dist/wisp-android.apk --title "wisp for Android 0.1.0" --notes-file -  # notes: install steps, unknown-sources prompt, WebView update, battery note
```
Expected: the release URL. `dist/` stays untracked (add to `.gitignore`).

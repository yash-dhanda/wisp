package app.wisp

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

class UserscriptTest {
    private val sample = """
        // ==UserScript==
        // @name         Dark Reader Lite
        // @namespace    https://example.org/ns
        // @version      1.2.3
        // @description  Makes pages dark
        // @match        *://*.example.com/*
        // @include      /^https:\/\/news\.[a-z]+\.org\/.*${'$'}/i
        // @exclude      *://www.example.com/private*
        // @exclude-match https://admin.example.com/*
        // @grant        GM_getValue
        // @grant        GM_setValue
        // @grant        GM.xmlHttpRequest
        // @grant        GM_addStyle
        // @require      https://cdn.example.org/lib.js
        // @downloadURL  https://example.org/dark.user.js
        // @updateURL    https://example.org/dark.meta.js
        // @noframes
        // @name:fr      Lecteur sombre
        // ==/UserScript==
        console.log("hi"); // trailing comment
    """.trimIndent()

    private fun meta(vararg lines: String) = parseMetadata("// ==UserScript==\n" + lines.joinToString("\n") { "// $it" } + "\n// ==/UserScript==\n")!!

    @Test fun metadataIsRead() {
        val m = parseMetadata(sample)!!
        assertEquals("Dark Reader Lite", m.name) // the @name:fr line is not the name
        assertEquals("https://example.org/ns", m.namespace)
        assertEquals("1.2.3", m.version)
        assertEquals("Makes pages dark", m.description)
        assertEquals(listOf("*://*.example.com/*"), m.matches)
        assertEquals(1, m.includes.size)
        assertEquals(listOf("*://www.example.com/private*"), m.excludes)
        assertEquals(listOf("https://admin.example.com/*"), m.excludeMatches)
        assertEquals(listOf("GM_getValue", "GM_setValue", "GM.xmlHttpRequest", "GM_addStyle"), m.grants)
        assertEquals(listOf("https://cdn.example.org/lib.js"), m.requires)
        assertEquals("https://example.org/dark.user.js", m.downloadUrl)
        assertEquals("https://example.org/dark.meta.js", m.updateUrl)
        assertTrue(m.noFrames)
        assertTrue(m.block.startsWith("// ==UserScript==") && m.block.endsWith("// ==/UserScript=="))
    }

    @Test fun defaultsAndOddInput() {
        val m = meta("@name Plain", "@match https://a.com/*")
        assertEquals("document-end", m.runAt) // the default
        assertFalse(m.noFrames)
        assertTrue(m.grants.isEmpty())
        assertEquals("document-start", meta("@name x", "@run-at document-start").runAt)
        assertEquals("document-idle", meta("@name x", "@run-at document-idle").runAt)
        assertEquals("document-body", meta("@name x", "@run-at document-body").runAt)
        assertEquals("document-end", meta("@name x", "@run-at whenever").runAt) // unknown value: the default
        assertTrue(meta("@name x", "@grant none").grants.isEmpty()) // none and no grants are the same
        assertEquals("Unnamed script", meta("@match https://a.com/*").name)
        assertNull(parseMetadata("console.log(1)"))
        assertNull(parseMetadata("// ==UserScript==\n// @name x\n"))
        assertNotNull(parseMetadata("﻿// ==UserScript==\r\n// @name x\r\n// ==/UserScript==\r\nvar a;"))
        assertEquals("x", parseMetadata("﻿// ==UserScript==\r\n// @name x\r\n// ==/UserScript==\r\n")!!.name)
    }

    @Test fun matchPatterns() {
        fun ok(p: String, url: String) = meta("@name t", "@match $p").appliesTo(url)
        assertTrue(ok("*://*.example.com/*", "https://www.example.com/a?b=1"))
        assertTrue(ok("*://*.example.com/*", "http://example.com/")) // *. also matches the bare domain
        assertTrue(ok("*://*.example.com/*", "https://a.b.example.com:8080/x"))
        assertFalse(ok("*://*.example.com/*", "https://notexample.com/"))
        assertFalse(ok("*://*.example.com/*", "https://example.com.evil.net/"))
        assertFalse(ok("*://*.example.com/*", "https://evil.net/?u=https://example.com/"))
        assertTrue(ok("<all_urls>", "https://anything.net/x"))
        assertTrue(ok("<all_urls>", "http://anything.net"))
        assertTrue(ok("http://example.com/*", "http://example.com/"))
        assertFalse(ok("http://example.com/*", "https://example.com/")) // http only means http only
        assertTrue(ok("https://example.com/*", "https://example.com")) // a bare address has the path /
        assertTrue(ok("https://example.com/docs/*/edit", "https://example.com/docs/42/edit"))
        assertFalse(ok("https://example.com/docs/*/edit", "https://example.com/docs/42/view"))
        assertTrue(ok("https://example.com/a*", "https://example.com/abc?x=1#frag"))
        assertFalse(ok("https://example.com/a", "https://example.com/a?x=1")) // the query is part of the path
        assertTrue(ok("*://example.com/*", "https://example.com:9000/p")) // no port in the pattern: any port
        assertFalse(ok("https://example.com:9000/*", "https://example.com/p"))
        assertTrue(ok("http://localhost:3000/*", "http://localhost:3000/x"))
        assertNull(Match.pattern("example.com/*")) // no scheme
        assertNull(Match.pattern("https://example.com")) // no path
        assertNull(Match.pattern("https://exa*mple.com/*"))
        assertNull(Match.pattern("https://*/*".replace("*/*", "*.*/x")))
    }

    @Test fun neverOnLocalOrOwnPages() {
        val all = meta("@name t", "@match <all_urls>", "@include *")
        for (u in listOf("file:///sdcard/a.html", "content://media/1", "about:blank", "data:text/html,hi", "chrome://x", "ftp://a.com/x", "javascript:1"))
            assertFalse(u, all.appliesTo(u))
        assertTrue(all.appliesTo("https://a.com/"))
    }

    @Test fun includeGlobsAndRegex() {
        fun ok(p: String, url: String) = meta("@name t", "@include $p").appliesTo(url)
        assertTrue(ok("https://example.com/*", "https://example.com/x"))
        assertTrue(ok("https://EXAMPLE.com/*", "https://example.com/x")) // globs ignore case
        assertTrue(ok("*example.com*", "http://www.example.com/a"))
        assertFalse(ok("https://example.com/", "https://example.com/x")) // no wildcard: the whole address
        assertTrue(ok("http*://example.com/*", "https://example.com/x"))
        assertTrue(ok("https://example.com/a.b", "https://example.com/a.b"))
        assertFalse(ok("https://example.com/a.b", "https://example.com/axb")) // a dot is a dot
        assertTrue(ok("/^https:\\/\\/example\\.com\\/(a|b)\\/.*/", "https://example.com/b/c"))
        assertFalse(ok("/^https:\\/\\/example\\.com\\/(a|b)\\/.*/", "https://example.com/c/c"))
        assertTrue(ok("/EXAMPLE/i", "https://example.com/"))
        assertFalse(ok("/EXAMPLE/", "https://example.com/"))
        assertFalse(ok("/([/", "https://example.com/")) // not a valid expression: matches nothing, never throws
    }

    @Test fun excludeBeatsInclude() {
        val m = parseMetadata(sample)!!.copy(noFrames = false)
        assertTrue(m.appliesTo("https://www.example.com/page"))
        assertFalse(m.appliesTo("https://www.example.com/private/x")) // @exclude
        assertFalse(m.appliesTo("https://admin.example.com/")) // @exclude-match
        assertTrue(m.appliesTo("https://news.some.org/today")) // the regex @include
        assertFalse(m.appliesTo("http://news.some.org/today")) // regex says https
        val onlyExclude = meta("@name t", "@exclude https://a.com/*")
        assertFalse(onlyExclude.appliesTo("https://b.com/")) // nothing to include: runs nowhere
        assertFalse(meta("@name t").appliesTo("https://a.com/"))
        val both = meta("@name t", "@match https://a.com/*", "@include https://a.com/x*", "@exclude https://a.com/x/y*")
        assertFalse(both.appliesTo("https://a.com/x/y/z"))
        assertTrue(both.appliesTo("https://a.com/x/z"))
    }

    @Test fun noFramesMeansTopPageOnly() {
        val m = meta("@name t", "@match https://a.com/*", "@noframes")
        assertTrue(m.appliesTo("https://a.com/", isTop = true))
        assertFalse(m.appliesTo("https://a.com/", isTop = false))
        assertTrue(meta("@name t", "@match https://a.com/*").appliesTo("https://a.com/", isTop = false))
    }

    @Test fun addressesToInstall() {
        assertTrue(isUserscriptUrl("https://greasyfork.org/scripts/1/code/x.user.js"))
        assertTrue(isUserscriptUrl("https://raw.githubusercontent.com/u/r/main/a.USER.JS?token=1#x"))
        assertFalse(isUserscriptUrl("https://example.com/a.js"))
        assertFalse(isUserscriptUrl("https://example.com/a.user.js.html"))
        assertFalse(isUserscriptUrl("https://example.com/page?f=a.user.js"))
        assertFalse(isUserscriptUrl("file:///sdcard/a.user.js"))
        assertFalse(isUserscriptUrl("content://x/a.user.js"))
    }

    @Test fun normalize() {
        assertEquals("https://a.com/", Match.normalize("https://a.com"))
        assertEquals("https://a.com/?x=1", Match.normalize("https://a.com?x=1#f"))
        assertEquals("https://a.com/p", Match.normalize("https://a.com/p#f"))
    }

    @Test fun jsStringsAreSafe() {
        assertEquals("\"a\\\"b\\\\c\\n\"", UserscriptJs.jsString("a\"b\\c\n"))
        val s = UserscriptJs.jsString("</script> ")
        assertFalse(s.contains("<") || s.contains(' '))
    }

    private fun node(): String? = listOf(System.getProperty("user.home") + "/.local/node/bin/node", "/usr/bin/node", "/usr/local/bin/node").firstOrNull { File(it).canExecute() }

    private fun check(js: String, name: String): Pair<Int, String> {
        val f = Files.createTempFile(name, ".js").toFile().also { it.writeText(js); it.deleteOnExit() }
        val p = ProcessBuilder(node(), "--check", f.path).redirectErrorStream(true).start()
        val out = p.inputStream.bufferedReader().readText()
        return p.waitFor() to out
    }

    @Test fun wrapperIsValidJavaScript() {
        assumeTrue("node not installed", node() != null)
        val m = parseMetadata(sample)!!
        val s = UserScript("0123456789ab", m, sample, "var lib = 1;", true, emptySet(), "")
        val js = UserscriptJs.script(s, "tok123", "wabc")
        val (code, out) = check(js, "wrapper")
        assertEquals(out, 0, code)
        assertTrue(js.contains("GM_getValue") && js.contains("unsafeWindow") && js.contains("if(!topWin)return;"))
        assertTrue(js.contains("var lib = 1;"))
        // every run-at, no grants, a script ending in a line comment, and a name that needs escaping
        for (at in listOf("document-start", "document-body", "document-end", "document-idle")) {
            val src = "// ==UserScript==\n// @name  It's \"odd\" </script>\n// @match <all_urls>\n// @run-at $at\n// ==/UserScript==\nvar x = 1 // no newline after"
            val one = UserScript("aaaaaaaaaaaa", parseMetadata(src)!!, src, "", true, emptySet(), "")
            val (c, o) = check(UserscriptJs.script(one, "t", "w1"), "run-$at")
            assertEquals(o, 0, c)
        }
        // a script that does not parse is only its own problem: the wrapper around it is still checked separately
        val bad = UserScript("bbbbbbbbbbbb", meta("@name bad", "@match <all_urls>"), "function (", "", true, emptySet(), "")
        assertTrue(check(UserscriptJs.script(bad, "t", "w1"), "bad").first != 0)
    }
}

class ScriptStoreTest {
    private fun dir() = Files.createTempDirectory("scripts").toFile().also { it.deleteOnExit() }
    private fun src(name: String, version: String = "1") = "// ==UserScript==\n// @name $name\n// @namespace n\n// @version $version\n// @match https://a.com/*\n// ==/UserScript==\nvar a = 1;"

    @Test fun installSwitchAndReload() {
        val root = dir()
        val st = ScriptStore(root)
        val a = st.install(src("A"), "", "https://x.org/a.user.js")
        assertTrue(ScriptStore.validId(a.id))
        assertEquals(listOf("A"), st.activeFor("work").map { it.meta.name })
        st.setOff(a.id, "work", true)
        assertTrue(st.activeFor("work").isEmpty())
        assertEquals(1, st.activeFor("play").size)
        st.setEnabled(a.id, false)
        assertTrue(st.activeFor("play").isEmpty())
        st.setEnabled(a.id, true)
        // a new run reads the same state back
        val again = ScriptStore(root)
        assertEquals(1, again.list().size)
        assertEquals(setOf("work"), again.get(a.id)!!.off)
        assertEquals("https://x.org/a.user.js", again.get(a.id)!!.sourceUrl)
        // the same name and namespace is an update: same id, switches kept
        val b = again.install(src("A", "2"), "var r;", "")
        assertEquals(a.id, b.id)
        assertEquals(setOf("work"), b.off)
        assertEquals("2", b.meta.version)
        assertEquals("https://x.org/a.user.js", b.sourceUrl)
        assertEquals(1, again.list().size)
        again.renameProfile("work", "job")
        assertEquals(setOf("job"), again.get(a.id)!!.off)
        again.forgetProfile("job")
        assertTrue(again.get(a.id)!!.off.isEmpty())
        again.remove(a.id)
        assertTrue(ScriptStore(root).list().isEmpty())
        assertFalse(File(root, a.id + ".user.js").exists())
    }

    @Test fun limitsAndTokens() {
        val st = ScriptStore(dir())
        val big = src("Big") + "//" + "x".repeat(SCRIPT_MAX_BYTES)
        assertTrue(runCatching { st.install(big, "", "") }.isFailure)
        assertTrue(runCatching { st.install("var a;", "", "") }.isFailure)
        val a = st.install(src("A"), "", "")
        val t = st.tokenFor(a.id)
        assertEquals(32, t.length)
        assertEquals(t, st.tokenFor(a.id))
        assertEquals(a.id, st.byToken(t, "p")!!.id)
        assertNull(st.byToken("nope", "p"))
        st.setOff(a.id, "p", true)
        assertNull(st.byToken(t, "p")) // switched off in that profile: its values are closed to the page too
        assertNotNull(st.byToken(t, "q"))
        st.setEnabled(a.id, false)
        assertNull(st.byToken(t, "q"))
    }

    @Test fun valuesAreKeptAndCapped() {
        val d = dir()
        val f = File(d, "prof/vals/x.v") // the profile folder "prof" is not made yet
        val v = ScriptValues(f)
        assertTrue(v.set("a", "\"tab\\there\""))
        assertTrue(v.set("multi\nline", "{\"k\":\"line1\\nline2\"}"))
        assertTrue(v.set("back\\slash\tkey", "1"))
        v.flush()
        assertFalse(f.exists()) // the profile's own folder is not there: nothing is made for a deleted profile
        File(d, "prof").mkdir() // the profile exists now
        assertTrue(v.set("again", "2"))
        v.flush()
        val back = ScriptValues(f)
        assertEquals("\"tab\\there\"", back.get("a"))
        assertEquals("{\"k\":\"line1\\nline2\"}", back.get("multi\nline"))
        assertEquals("1", back.get("back\\slash\tkey"))
        assertEquals(listOf("a", "multi\nline", "back\\slash\tkey", "again"), back.keys())
        back.delete("a")
        assertNull(back.get("a"))
        // a megabyte in all
        val c = ScriptValues(File(d, "prof/vals/y.v"))
        assertTrue(c.set("big", "x".repeat(VALUES_MAX_CHARS - 10)))
        assertFalse(c.set("more", "y".repeat(100)))
        assertTrue(c.set("big", "z".repeat(100))) // replacing frees the old value's room
        assertTrue(c.set("more", "y".repeat(100)))
        assertEquals("a\\tb\\n\\\\", ScriptValues.escape("a\tb\n\\"))
        assertEquals("a\tb\n\\", ScriptValues.unescape("a\\tb\\n\\\\"))
    }
}

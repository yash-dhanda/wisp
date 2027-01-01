package app.wisp

import android.app.Application
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.net.ServerSocket
import kotlin.concurrent.thread
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** Userscripts' files and menu commands, and what a page's own worker is told about the phone. */
@RunWith(AndroidJUnit4::class)
class ScriptTest {
    private val ins = InstrumentationRegistry.getInstrumentation()
    private val app = ins.targetContext.applicationContext as Application
    private val server = ServerSocket(0, 50)
    // Not 127.0.0.1: once any test has had a proxy, the wall stays up and every page goes through wisp's helper, which gives a
    // page on this phone itself no login.
    private val base = "http://${Stage.own}:${server.localPort}"
    private lateinit var hub: Hub

    private fun <T> main(block: () -> T): T { var r: Result<T>? = null; ins.runOnMainSync { r = runCatching(block) }; return r!!.getOrThrow() }
    private fun waitFor(what: String, ok: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + 20_000
        while (!ok()) { check(SystemClock.uptimeMillis() < end) { "timed out waiting for $what: ${main { "${hub.state.value.message} / ${title()}" }}" }; SystemClock.sleep(50) }
    }

    private val worker = "<!doctype html><title>w</title><script>const u=URL.createObjectURL(new Blob(['postMessage(navigator.hardwareConcurrency)'],{type:'text/javascript'}));" +
        "new Worker(u).onmessage=e=>document.title='cores '+e.data+' '+navigator.hardwareConcurrency</script>"

    private val sandboxed = "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; sandbox\r\nX-Content-Type-Options: nosniff\r\n"

    @Before fun start() {
        assumeTrue(Engine.supported())
        thread(isDaemon = true) {
            while (true) {
                val c = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) {
                    runCatching {
                        c.use {
                            val path = parseHead(readHead(c.getInputStream()) ?: return@use).first.split(' ')[1]
                            fun answer(type: String, body: ByteArray, status: String = "200 OK", more: String = "") =
                                c.getOutputStream().apply { write("HTTP/1.1 $status\r\nContent-Type: $type\r\nContent-Length: ${body.size}\r\nConnection: close\r\n$more\r\n".toByteArray() + body); flush() }
                            when (path) {
                                "/moved" -> answer("text/plain", ByteArray(0), "302 Found", "Location: /bytes\r\n")
                                "/bytes" -> answer("application/x-test", byteArrayOf(0, -1, 10, 65))
                                "/text" -> answer("text/css; charset=utf-8", "héllo".toByteArray())
                                "/worker" -> answer("text/html", worker.toByteArray())
                                // As raw.githubusercontent.com sends a script: plain text, sandboxed.
                                "/raw.user.js" -> answer("text/plain; charset=utf-8", script("// @require $base/raw-lib.js", "document.title=lib;").toByteArray(), more = sandboxed)
                                "/raw-lib.js" -> answer("text/plain; charset=utf-8", "var lib='from the library';".toByteArray(), more = sandboxed)
                                else -> answer("text/html", "<!doctype html><title>page</title>x".toByteArray())
                            }
                        }
                    }
                }
            }
        }
        hub = main { Hub(app, Profiles(File(app.cacheDir, "scripttest-" + SystemClock.uptimeMillis())), Rules(""), keeper = false) }
        main { hub.scripts.list().forEach { hub.deleteScript(it.id) }; hub.profiles.create("s") }
    }

    @After fun end() {
        runCatching { server.close() }
        main { hub.scripts.list().forEach { hub.deleteScript(it.id) }; hub.delete("s") }
    }

    private fun title() = hub.pageOf("s")?.title.orEmpty()
    private fun open(path: String) { main { hub.profiles.setLastUrl("s", "$base$path"); hub.open("s") } }
    private fun script(head: String, body: String) = "// ==UserScript==\n// @name t\n// @match *://*/*\n$head\n// ==/UserScript==\n$body"

    @Test fun aScriptReadsItsResources() {
        val s = script(
            "// @resource bin $base/moved\n// @resource words $base/text\n// @grant GM_getResourceText\n// @grant GM_getResourceURL",
            "document.title=GM_getResourceText('words')+' '+GM_getResourceURL('bin');",
        )
        open("/first")
        // A new Hub may still be putting the proxy setting in place, and opens the profile only then.
        waitFor("the page") { main { title() } == "page" }
        main { hub.offerScript(s, "$base/t.user.js") }
        main { hub.acceptOffer() }
        waitFor("the install") { main { hub.scripts.list().size == 1 } }
        main { hub.go("$base/second") }
        waitFor("the resources") { main { title() } == "héllo data:application/x-test;base64,AP8KQQ==" }
    }

    @Test fun aScriptFromARawGitHubLinkIsOfferedAndInstalled() {
        open("/raw.user.js")
        waitFor("the offer") { main { hub.state.value.offer?.name } == "t" }
        main { hub.acceptOffer() }
        waitFor("the install") { main { hub.scripts.list().size == 1 } }
        main { hub.go("$base/second") }
        waitFor("it to run") { main { title() } == "from the library" }
    }

    @Test fun aScriptsMenuCommandRuns() {
        main {
            hub.scripts.install(script("// @grant GM_registerMenuCommand", "GM_registerMenuCommand('Say so',function(){document.title='said'});"), "", "")
        }
        open("/first")
        waitFor("the page") { main { title() } == "page" }
        main { hub.readScriptMenu() }
        waitFor("the command") { main { hub.state.value.commands.map { it.text } } == listOf("Say so") }
        main { hub.runScriptCommand(hub.state.value.commands.single().number) }
        waitFor("it to run") { main { title() } == "said" }
    }

    /** A worker made of the page's own code is told the same core count as the page, not the phone's. */
    @Test fun aWorkerSeesTheProfilesCores() {
        main { hub.profiles.fileOf("s", "fp_seed").writeBytes(ByteArray(16).also { it[1] = 5 }) } // 16 cores
        open("/worker")
        waitFor("the worker") { main { title() }.startsWith("cores ") }
        assertEquals("cores 16 16", main { title() })
    }
}

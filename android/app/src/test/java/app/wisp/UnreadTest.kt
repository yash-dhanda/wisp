package app.wisp

import java.io.File
import java.io.IOException
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** A file that is there and cannot be read for a moment is not a missing one: nothing new may take its place. */
class UnreadTest {
    private val root: File = Files.createTempDirectory("wisp-unread").toFile()

    private fun source(name: String) = "// ==UserScript==\n// @name $name\n// @match *://*/*\n// ==/UserScript==\n"

    /** While `during` runs, `file` is there and reading it fails: a folder stands in its place. */
    private fun unreadable(file: File, during: () -> Unit) {
        val aside = File(file.path + ".aside")
        check(file.renameTo(aside) && file.mkdir())
        try { during() } finally { check(file.delete() && aside.renameTo(file)) }
    }

    @Test fun aListOfScriptsThatCannotBeReadIsNotWrittenOver() {
        val one = ScriptStore(root).install(source("one"), "", "")
        val before = File(root, "index").readText()
        var refused = false
        unreadable(File(root, "index")) {
            val store = ScriptStore(root)
            refused = runCatching { store.install(source("two"), "", "") }.isFailure
            store.setEnabled(one.id, false)
        }
        assertTrue("the install says it failed", refused)
        assertEquals(before, File(root, "index").readText())
        // Not even tried: here the folder in its place stops the write, on a phone nothing would.
        assertEquals(listOf("index", "${one.id}.user.js"), root.list()!!.sorted().reversed())
    }

    @Test fun aScriptThatCannotBeReadStaysInTheList() {
        val first = ScriptStore(root)
        val one = first.install(source("one"), "", "")
        val two = first.install(source("two"), "x()", "")
        for (gone in listOf("${one.id}.user.js", "${two.id}.req")) {
            unreadable(File(root, gone)) { ScriptStore(root).install(source("three"), "", "") }
            assertEquals(setOf("one", "two", "three"), ScriptStore(root).list().map { it.meta.name }.toSet())
        }
    }

    @Test fun savedValuesThatCannotBeReadAreNotWrittenOver() {
        val file = File(root, "a.v")
        ScriptValues(file).apply { set("kept", "1"); flush() }
        lateinit var values: ScriptValues
        var took = true
        unreadable(file) {
            values = ScriptValues(file)
            took = values.set("new", "2")
        }
        values.flush()
        assertEquals("the script is told the value was not saved", false, took)
        assertEquals("1", ScriptValues(file).get("kept"))
    }

    /** Every browser whose id is not in this list is removed at start, logins and all. */
    @Test fun profilesThatCannotBeListedAreNotTakenForNone() {
        val profiles = Profiles(File(root, "profiles"))
        profiles.create("work"); profiles.engineId("work")
        check(profiles.root.deleteRecursively() && profiles.root.createNewFile())
        assertTrue(runCatching { profiles.engineIds() }.exceptionOrNull() is IOException)
    }
}

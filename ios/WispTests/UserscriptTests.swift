import JavaScriptCore
import XCTest
@testable import Wisp

/// The metadata block, the match rules and the store: the same cases as Android's UserscriptTest.
final class UserscriptTests: XCTestCase {
    private let sample = #"""
        // ==UserScript==
        // @name         Dark Reader Lite
        // @namespace    https://example.org/ns
        // @version      1.2.3
        // @description  Makes pages dark
        // @match        *://*.example.com/*
        // @include      /^https:\/\/news\.[a-z]+\.org\/.*$/i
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
        """#

    private func meta(_ lines: String...) -> ScriptMeta {
        parseMetadata("// ==UserScript==\n" + lines.map { "// \($0)" }.joined(separator: "\n") + "\n// ==/UserScript==\n")!
    }

    func testMetadataIsRead() throws {
        let m = try XCTUnwrap(parseMetadata(sample))
        XCTAssertEqual(m.name, "Dark Reader Lite") // the @name:fr line is not the name
        XCTAssertEqual(m.namespace, "https://example.org/ns")
        XCTAssertEqual(m.version, "1.2.3")
        XCTAssertEqual(m.description, "Makes pages dark")
        XCTAssertEqual(m.matches, ["*://*.example.com/*"])
        XCTAssertEqual(m.includes.count, 1)
        XCTAssertEqual(m.excludes, ["*://www.example.com/private*"])
        XCTAssertEqual(m.excludeMatches, ["https://admin.example.com/*"])
        XCTAssertEqual(m.grants, ["GM_getValue", "GM_setValue", "GM.xmlHttpRequest", "GM_addStyle"])
        XCTAssertEqual(m.requires, ["https://cdn.example.org/lib.js"])
        XCTAssertEqual(m.downloadUrl, "https://example.org/dark.user.js")
        XCTAssertEqual(m.updateUrl, "https://example.org/dark.meta.js")
        XCTAssertTrue(m.noFrames)
        XCTAssertTrue(m.block.hasPrefix("// ==UserScript==") && m.block.hasSuffix("// ==/UserScript=="))
    }

    func testDefaultsAndOddInput() {
        let m = meta("@name Plain", "@match https://a.com/*")
        XCTAssertEqual(m.runAt, "document-end")
        XCTAssertFalse(m.noFrames)
        XCTAssertTrue(m.grants.isEmpty)
        for at in ["document-start", "document-idle", "document-body"] { XCTAssertEqual(meta("@name x", "@run-at \(at)").runAt, at) }
        XCTAssertEqual(meta("@name x", "@run-at whenever").runAt, "document-end")
        XCTAssertTrue(meta("@name x", "@grant none").grants.isEmpty)
        XCTAssertEqual(meta("@match https://a.com/*").name, "Unnamed script")
        XCTAssertNil(parseMetadata("console.log(1)"))
        XCTAssertNil(parseMetadata("// ==UserScript==\n// @name x\n"))
        XCTAssertEqual(parseMetadata("\u{feff}// ==UserScript==\r\n// @name x\r\n// ==/UserScript==\r\nvar a;")?.name, "x")
    }

    func testMatchPatterns() {
        func ok(_ p: String, _ url: String) -> Bool { meta("@name t", "@match \(p)").applies(to: url) }
        XCTAssertTrue(ok("*://*.example.com/*", "https://www.example.com/a?b=1"))
        XCTAssertTrue(ok("*://*.example.com/*", "http://example.com/")) // *. also matches the bare domain
        XCTAssertTrue(ok("*://*.example.com/*", "https://a.b.example.com:8080/x"))
        XCTAssertFalse(ok("*://*.example.com/*", "https://notexample.com/"))
        XCTAssertFalse(ok("*://*.example.com/*", "https://example.com.evil.net/"))
        XCTAssertFalse(ok("*://*.example.com/*", "https://evil.net/?u=https://example.com/"))
        XCTAssertTrue(ok("<all_urls>", "https://anything.net/x"))
        XCTAssertTrue(ok("<all_urls>", "http://anything.net"))
        XCTAssertTrue(ok("http://example.com/*", "http://example.com/"))
        XCTAssertFalse(ok("http://example.com/*", "https://example.com/"))
        XCTAssertTrue(ok("https://example.com/*", "https://example.com"))
        XCTAssertTrue(ok("https://example.com/docs/*/edit", "https://example.com/docs/42/edit"))
        XCTAssertFalse(ok("https://example.com/docs/*/edit", "https://example.com/docs/42/view"))
        XCTAssertTrue(ok("https://example.com/a*", "https://example.com/abc?x=1#frag"))
        XCTAssertFalse(ok("https://example.com/a", "https://example.com/a?x=1"))
        XCTAssertTrue(ok("*://example.com/*", "https://example.com:9000/p"))
        XCTAssertFalse(ok("https://example.com:9000/*", "https://example.com/p"))
        XCTAssertTrue(ok("http://localhost:3000/*", "http://localhost:3000/x"))
        for bad in ["example.com/*", "https://example.com", "https://exa*mple.com/*", "https://*.*/x"] {
            XCTAssertNil(ScriptMatch.pattern(bad), bad)
        }
    }

    func testNeverOnLocalOrOwnPages() {
        let all = meta("@name t", "@match <all_urls>", "@include *")
        for u in ["file:///a.html", "content://media/1", "about:blank", "data:text/html,hi", "ftp://a.com/x", "javascript:1"] {
            XCTAssertFalse(all.applies(to: u), u)
        }
        XCTAssertTrue(all.applies(to: "https://a.com/"))
    }

    func testIncludeGlobsAndRegex() {
        func ok(_ p: String, _ url: String) -> Bool { meta("@name t", "@include \(p)").applies(to: url) }
        XCTAssertTrue(ok("https://example.com/*", "https://example.com/x"))
        XCTAssertTrue(ok("https://EXAMPLE.com/*", "https://example.com/x"))
        XCTAssertTrue(ok("*example.com*", "http://www.example.com/a"))
        XCTAssertFalse(ok("https://example.com/", "https://example.com/x"))
        XCTAssertTrue(ok("http*://example.com/*", "https://example.com/x"))
        XCTAssertFalse(ok("https://example.com/a.b", "https://example.com/axb"))
        XCTAssertTrue(ok(#"/^https:\/\/example\.com\/(a|b)\/.*/"#, "https://example.com/b/c"))
        XCTAssertFalse(ok(#"/^https:\/\/example\.com\/(a|b)\/.*/"#, "https://example.com/c/c"))
        XCTAssertTrue(ok("/EXAMPLE/i", "https://example.com/"))
        XCTAssertFalse(ok("/EXAMPLE/", "https://example.com/"))
        XCTAssertFalse(ok("/([/", "https://example.com/"))
    }

    func testExcludeBeatsIncludeAndNoFrames() throws {
        var m = try XCTUnwrap(parseMetadata(sample))
        XCTAssertFalse(m.applies(to: "https://www.example.com/page", isTop: false)) // @noframes
        m.noFrames = false
        XCTAssertTrue(m.applies(to: "https://www.example.com/page"))
        XCTAssertFalse(m.applies(to: "https://www.example.com/private/x"))
        XCTAssertFalse(m.applies(to: "https://admin.example.com/"))
        XCTAssertTrue(m.applies(to: "https://news.some.org/today"))
        XCTAssertFalse(m.applies(to: "http://news.some.org/today"))
        XCTAssertFalse(meta("@name t", "@exclude https://a.com/*").applies(to: "https://b.com/"))
        XCTAssertFalse(meta("@name t").applies(to: "https://a.com/"))
    }

    func testAddressesToInstall() {
        XCTAssertTrue(isUserscriptURL("https://greasyfork.org/scripts/1/code/x.user.js"))
        XCTAssertTrue(isUserscriptURL("https://raw.githubusercontent.com/u/r/main/a.USER.JS?token=1#x"))
        for u in ["https://example.com/a.js", "https://example.com/a.user.js.html", "https://example.com/page?f=a.user.js", "file:///a.user.js"] {
            XCTAssertFalse(isUserscriptURL(u), u)
        }
    }

    /// The wrapper is a program that parses, for every run time and for a name that needs escaping.
    func testWrapperIsValidJavaScript() throws {
        let context = try XCTUnwrap(JSContext())
        func parses(_ js: String) -> Bool {
            context.exception = nil
            context.setObject(js, forKeyedSubscript: "src" as NSString)
            context.evaluateScript("new Function(src)")
            return context.exception == nil
        }
        for at in ["document-start", "document-body", "document-end", "document-idle"] {
            let src = "// ==UserScript==\n// @name  It's \"odd\" </script>\n// @match <all_urls>\n// @run-at \(at)\n// @grant GM_getValue\n// ==/UserScript==\nvar x = 1 // no newline after"
            let s = UserScript(id: "0123456789ab", meta: parseMetadata(src)!, source: src, required: "var lib = 1;", enabled: true, off: [], sourceUrl: "")
            let js = UserscriptJS.script(s, token: "tok", bridge: "wabc", values: ["k\u{2028}": "\"</script>\""])
            XCTAssertTrue(parses(js), "\(at): \(context.exception?.toString() ?? "")")
            XCTAssertTrue(js.hasPrefix(UserscriptJS.mark))
        }
    }
}

final class ScriptStoreTests: XCTestCase {
    private var dir: URL!

    override func setUp() {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-scripts-\(UUID().uuidString)")
    }

    override func tearDown() { try? FileManager.default.removeItem(at: dir) }

    private func src(_ name: String, _ version: String = "1") -> String {
        "// ==UserScript==\n// @name \(name)\n// @namespace n\n// @version \(version)\n// @match https://a.com/*\n// ==/UserScript==\nvar a = 1;"
    }

    func testInstallSwitchAndReload() throws {
        let st = ScriptStore(root: dir)
        let a = try st.install(src("A"), required: "", sourceUrl: "https://x.org/a.user.js")
        XCTAssertEqual(st.active(for: "work").map(\.meta.name), ["A"])
        st.setOff(a.id, "work", true)
        XCTAssertTrue(st.active(for: "work").isEmpty)
        XCTAssertEqual(st.active(for: "play").count, 1)
        st.setEnabled(a.id, false)
        XCTAssertTrue(st.active(for: "play").isEmpty)
        st.setEnabled(a.id, true)
        let again = ScriptStore(root: dir)
        XCTAssertEqual(again.list().count, 1)
        XCTAssertEqual(again.get(a.id)?.off, ["work"])
        XCTAssertEqual(again.get(a.id)?.sourceUrl, "https://x.org/a.user.js")
        let b = try again.install(src("A", "2"), required: "var r;", sourceUrl: "")
        XCTAssertEqual(b.id, a.id)
        XCTAssertEqual(b.off, ["work"])
        XCTAssertEqual(b.meta.version, "2")
        XCTAssertEqual(b.sourceUrl, "https://x.org/a.user.js")
        again.renameProfile("work", "job")
        XCTAssertEqual(again.get(a.id)?.off, ["job"])
        again.forgetProfile("job")
        XCTAssertEqual(again.get(a.id)?.off, [])
        again.remove(a.id)
        XCTAssertTrue(ScriptStore(root: dir).list().isEmpty)
        XCTAssertFalse(FileManager.default.fileExists(atPath: dir.appendingPathComponent("\(a.id).user.js").path))
    }

    func testLimitsAndTokens() throws {
        let st = ScriptStore(root: dir)
        XCTAssertThrowsError(try st.install(src("Big") + "//" + String(repeating: "x", count: scriptMaxBytes), required: "", sourceUrl: ""))
        XCTAssertThrowsError(try st.install("var a;", required: "", sourceUrl: ""))
        let a = try st.install(src("A"), required: "", sourceUrl: "")
        let t = st.token(for: a.id)
        XCTAssertEqual(t.count, 32)
        XCTAssertEqual(st.token(for: a.id), t)
        XCTAssertEqual(st.script(token: t, profile: "p")?.id, a.id)
        XCTAssertNil(st.script(token: "nope", profile: "p"))
        st.setOff(a.id, "p", true)
        XCTAssertNil(st.script(token: t, profile: "p")) // switched off there: its values are closed to the page too
        XCTAssertNotNil(st.script(token: t, profile: "q"))
        st.setEnabled(a.id, false)
        XCTAssertNil(st.script(token: t, profile: "q"))
    }

    func testValuesAreKeptAndCapped() {
        let file = dir.appendingPathComponent("prof/scriptvalues/x.json")
        var v = ScriptValues(file: file)
        XCTAssertTrue(v.set("a", "\"tab\\there\""))
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path), "nothing is made for a deleted profile")
        try? FileManager.default.createDirectory(at: dir.appendingPathComponent("prof"), withIntermediateDirectories: true)
        XCTAssertTrue(v.set("again", "2"))
        XCTAssertEqual(ScriptValues(file: file).all, ["a": "\"tab\\there\"", "again": "2"])
        v.delete("a")
        XCTAssertNil(ScriptValues(file: file).all["a"])
        var c = ScriptValues(file: dir.appendingPathComponent("prof/scriptvalues/y.json"))
        XCTAssertTrue(c.set("big", String(repeating: "x", count: valuesMaxChars - 10)))
        XCTAssertFalse(c.set("more", String(repeating: "y", count: 100)))
        XCTAssertTrue(c.set("big", "z"))
        XCTAssertTrue(c.set("more", String(repeating: "y", count: 100)))
    }
}

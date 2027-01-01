import XCTest
@testable import Wisp

/// What a record keeps, and what a sync decides. No network and no WebKit.
final class SyncTests: XCTestCase {
    /// As Android might write it, with things this wisp knows nothing of or cannot use.
    private let theirs = #"""
    {"wisp":"1","name":"work","from":"android","tz":"Europe\/Paris","home":"https://home.example","future":{"n":9007199254740993,"x":[1,null,true]},
     "flags":"pinned sparkle","history":[["https://a.example/","A"]],"last_url":"https://a.example/","seed":"0102030405060708090a0b0c0d0e0f10",
     "proxy":["socks5","p.example","1080","u","p"],"ads_on":"a.example",
     "cookies":[["sid","1","example.com","/","4000000000","shn"],["bad;name","1","example.com","/","0",""]],
     "storage":[["https://a.example",[["k","v"]]],["https://b.example",[["k","v"]]]]}
    """#

    private func record(_ text: String) throws -> ProfileRecord { try ProfileRecord(json: Data(text.utf8)) }

    /// What this phone reads back when nothing changed: WebKit does not say SameSite=None.
    private func same(_ r: ProfileRecord) -> ProfileNow {
        var now = ProfileNow(profile: r.profile, ads: r.ads, asked: ["https://a.example"])
        now.profile.cookies = now.profile.cookies.map { var c = $0; c.sameSite = c.sameSite == "none" ? "" : c.sameSite; return c }
        now.profile.storage["https://b.example"] = nil // not asked, so not known
        return now
    }

    func testNothingChangedIsTheSameContent() throws {
        let base = try record(theirs)
        let merged = base.with(same(base))
        XCTAssertEqual(merged.mark, base.mark)
        XCTAssertEqual(try record(String(decoding: merged.json(), as: UTF8.self)).mark, base.mark)
    }

    func testTheOrderAndTheWriterDoNotCount() throws {
        let a = try record(#"{"wisp":"1","name":"a","from":"ios","flags":"lite pinned","cookies":[["a","1","x.example","/","0",""],["b","1","x.example","/","0",""]],"storage":[["https://a.example",[["1","1"],["2","2"]]],["https://e.example",[]]]}"#)
        let b = try record(#"{"name":"a","wisp":"1","from":"mac","flags":"pinned lite","storage":[["https://a.example",[["2","2"],["1","1"]]]],"cookies":[["b","1","x.example","/","0",""],["a","1","x.example","/","0",""]]}"#)
        XCTAssertEqual(a.mark, b.mark)
        XCTAssertNotEqual(a.mark, try record(#"{"wisp":"1","name":"b"}"#).mark)
    }

    func testWhatThisWispDoesNotKnowIsWrittenBack() throws {
        let base = try record(theirs)
        var now = same(base)
        now.profile.name = "renamed"
        now.profile.pinned = false
        now.profile.lite = true
        now.profile.cookies.append(WebCookie(name: "new", value: "2", domain: "example.com", hostOnly: true))
        now.profile.storage["https://a.example"] = ["k": "w"]
        now.ads = ["a.example", "b.example"]
        let m = base.with(now)
        let f = try XCTUnwrap(JSONSerialization.jsonObject(with: m.json()) as? [String: Any])
        XCTAssertEqual(f["tz"] as? String, "Europe/Paris")
        XCTAssertEqual(f["home"] as? String, "https://home.example")
        let future = try XCTUnwrap(f["future"] as? [String: Any])
        XCTAssertEqual((future["n"] as? NSNumber)?.int64Value, 9_007_199_254_740_993)
        XCTAssertEqual((future["x"] as? [Any])?.count, 3)
        XCTAssertEqual(Set((f["flags"] as! String).split(separator: " ").map(String.init)), ["sparkle", "lite"])
        XCTAssertEqual(f["name"] as? String, "renamed")
        XCTAssertEqual(f["ads_on"] as? String, "a.example\nb.example")
        XCTAssertEqual(f["proxy"] as? [String], ["socks5", "p.example", "1080", "u", "p"])
        let cookies = try XCTUnwrap(f["cookies"] as? [[String]])
        XCTAssertTrue(cookies.contains(["sid", "1", "example.com", "/", "4000000000", "shn"]), "SameSite=None, which WebKit does not say")
        XCTAssertTrue(cookies.contains { $0[0] == "new" })
        XCTAssertTrue(cookies.contains { $0[0] == "bad;name" }, "a row this wisp cannot use")
        XCTAssertEqual(m.profile.storage, ["https://a.example": ["k": "w"], "https://b.example": ["k": "v"]], "an origin that was not read keeps what the record had")
    }

    func testASiteThatWasReadAndIsEmptyLosesItsStorage() throws {
        let base = try record(theirs)
        var now = same(base)
        now.profile.storage = [:]
        XCTAssertEqual(base.with(now).profile.storage, ["https://b.example": ["k": "v"]])
    }

    func testACookieThatIsGoneIsGone() throws {
        let base = try record(theirs)
        var now = same(base)
        now.profile.cookies = []
        XCTAssertEqual(base.with(now).profile.cookies, [])
    }

    func testAProxyThatCannotBeReadStaysAndLocks() throws {
        for proxy in [#"["quic","p.example","1","",""]"#, #"["http","p.example","99999","",""]"#, #""p.example:1""#, #"["http"]"#, #"{"kind":"http"}"#] {
            let base = try record(#"{"wisp":"1","name":"a","proxy":\#(proxy)}"#)
            XCTAssertTrue(base.profile.locked, "must not go direct: \(proxy)")
            XCTAssertEqual(base.profile.proxy, ProxySpec())
            let kept = base.with(ProfileNow(profile: SharedProfile(name: "b", locked: true)))
            XCTAssertTrue(String(decoding: try kept.json(), as: UTF8.self).contains("\"proxy\""), proxy)
            XCTAssertTrue(kept.profile.locked)
            // The user chose None here, or another one.
            XCTAssertFalse(String(decoding: try base.with(ProfileNow(profile: SharedProfile(name: "b"))).json(), as: UTF8.self).contains("\"proxy\""))
            let new = ProxySpec(kind: .http, host: "new.example", port: 1)
            XCTAssertEqual(base.with(ProfileNow(profile: SharedProfile(name: "b", proxy: new, locked: true))).profile.proxy, new)
        }
        XCTAssertFalse(try record(#"{"wisp":"1","name":"a"}"#).profile.locked)
        XCTAssertFalse(try record(#"{"wisp":"1","name":"a","proxy":["none","","","",""]}"#).profile.locked)
    }

    func testSettingsItCannotUseAreKept() throws {
        let odd = try record(#"{"wisp":"1","name":"a","seed":"zz","last_url":"gopher://x","ads_on":5}"#)
        let f = odd.with(ProfileNow(profile: SharedProfile(name: "a", seed: nil))).fields
        XCTAssertEqual(f["seed"] as? String, "zz")
        XCTAssertEqual(f["last_url"] as? String, "gopher://x")
        XCTAssertEqual(f["ads_on"] as? Int, 5)
    }

    func testWhatIsNotARecord() {
        for no in ["", "{", "[]", "null", "<!doctype html>", #"{"wisp":"2","name":"a"}"#, #"{"name":"a"}"#] { XCTAssertThrowsError(try record(no), no) }
    }

    func testMalformedKnownRecordFieldsAreRefused() {
        for fields in [
            #""cookies":"empty""#, #""cookies":[["sid",42,"x.example","/","0",""]]"#,
            #""storage":[["https://x.example",[["token",true]]]]"#, #""history":{}"#, #""flags":[]"#
        ] {
            XCTAssertThrowsError(try record(#"{"wisp":"1","name":"a",\#(fields)}"#))
        }
        XCTAssertThrowsError(try CommonRecord(json: Data(#"{"wisp":"1","bookmarks":[[42,"bad"]]}"#.utf8)))
    }

    func testBookmarksKeepTheRest() throws {
        let base = try CommonRecord(json: Data(#"{"wisp":"1","home":"https://h.example","search":"google","later":[1],"bookmarks":[["https://a.example/","A"],["ftp://x","X"]]}"#.utf8))
        XCTAssertEqual(base.bookmarks, [Page(url: "https://a.example/", title: "A")])
        XCTAssertEqual(base.with([Page(url: "https://a.example/", title: "A")], home: "https://h.example", google: true).mark, base.mark)
        let m = base.with([Page(url: "https://b.example/", title: "B")], home: "https://h.example", google: true)
        XCTAssertEqual(m.bookmarks.map(\.url), ["https://b.example/"])
        XCTAssertEqual(m.fields["search"] as? String, "google")
        XCTAssertEqual(m.fields["home"] as? String, "https://h.example")
        XCTAssertTrue(String(decoding: try m.json(), as: UTF8.self).contains("ftp:"))
        let off = m.with(m.bookmarks, home: nil, google: false)
        XCTAssertNil(off.fields["home"])
        XCTAssertEqual(off.search, "duckduckgo")
        XCTAssertNil(CommonRecord().with([], home: nil, google: false).search, "what was never chosen is not written")
    }

    // MARK: what to do

    private let id = String(repeating: "a", count: 32)

    func testWhatToPull() {
        func pull(_ version: Int, gone: Bool = false, here: Int?, deleted: Int? = nil) -> Pull {
            whatToPull(RemoteRecord(id: id, version: version, gone: gone), here: here, deleted: deleted)
        }
        XCTAssertEqual(pull(1, here: nil), .fetch, "new")
        XCTAssertEqual(pull(3, here: 2), .fetch, "changed elsewhere")
        XCTAssertEqual(pull(1, here: 0), .fetch, "sent from here, and the answer got lost")
        XCTAssertEqual(pull(3, here: 3), .nothing)
        XCTAssertEqual(pull(2, here: 3), .older, "an old version is refused")
        XCTAssertEqual(pull(2, gone: true, here: 3), .older)
        XCTAssertEqual(pull(4, gone: true, here: 3), .remove)
        XCTAssertEqual(pull(3, gone: true, here: 3), .nothing)
        XCTAssertEqual(pull(4, gone: true, here: nil), .nothing)
        XCTAssertEqual(pull(3, here: nil, deleted: 3), .nothing, "the user deleted it: the server hears next")
        XCTAssertEqual(pull(2, here: nil, deleted: 3), .nothing)
        XCTAssertEqual(pull(4, here: nil, deleted: 3), .fetch, "changed elsewhere after that: the server's wins")
    }

    func testWhatToSend() {
        func push(_ here: Int, _ remote: RemoteRecord?) -> Int? { versionToSend(here: here, remote) }
        XCTAssertEqual(push(0, nil), 1)
        XCTAssertEqual(push(5, nil), 1, "another account, or a server that lost it: never a reason to remove it here")
        XCTAssertEqual(push(5, RemoteRecord(id: id, version: 5)), 6)
        XCTAssertNil(push(4, RemoteRecord(id: id, version: 5)), "not over a version that is not here")
        XCTAssertNil(push(6, RemoteRecord(id: id, version: 5)))
        XCTAssertEqual(push(5, RemoteRecord(id: id, version: 5, gone: true)), 6)
    }

    /// Only a profile that the server has goes from a phone that was replaced or logged out.
    func testWhatMayGo() {
        XCTAssertTrue(mayGo(version: 1, unsent: false, tooBig: false))
        XCTAssertFalse(mayGo(version: 0, unsent: false, tooBig: false))
        XCTAssertFalse(mayGo(version: 3, unsent: true, tooBig: false), "a 409, for one")
        XCTAssertFalse(mayGo(version: 3, unsent: false, tooBig: true))
    }

    func testHowLongToWaitAfterFailures() {
        XCTAssertEqual((0...6).map { pauseAfter($0, beat: 30) }, [30, 30, 60, 120, 240, 300, 300])
        XCTAssertEqual(pauseAfter(1000, beat: 30), 300)
    }

    func testAFreeName() {
        let taken: Set<String> = ["work", "work-2"]
        XCTAssertEqual(freeName("new", taken: taken.contains), "new")
        XCTAssertEqual(freeName("work", taken: taken.contains), "work-3")
        let long = String(repeating: "x", count: 64)
        let other = freeName(long, taken: { $0 == long })
        XCTAssertTrue(validName(other) && other.hasSuffix("-2"), other)
    }

    func testARecordFileOnDisk() {
        let f = RecordFile(id: id, version: 12, sealed: Data([10, 0, 10, 1]))
        XCTAssertEqual(RecordFile(bytes: f.bytes), f)
        for no in ["", "WSR1", "WSR1 x 1\n", "WSR1 \(id) -1\n", "WSR2 \(id) 1\n", "WSR1 \(id) 1"] { XCTAssertNil(RecordFile(bytes: Data(no.utf8)), no) }
    }
}

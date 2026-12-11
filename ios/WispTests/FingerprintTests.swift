import XCTest
import WebKit
@testable import Wisp

final class FingerprintTests: XCTestCase {
    // Expected values come from src/fingerprint.rs (`traits` and `script(seed, false)`), run on this Mac.
    private let fixed: [(seed: [UInt8], cores: UInt32, memory: UInt32, screen: (Int, Int), head: String)] = [
        ([UInt8](repeating: 0, count: 16), 4, 4, (1366, 768),
         "(()=>{const S=[0,0,0,0],HC=4,DM=4,DESK=false,SW=1366,SH=768;"),
        ([UInt8](repeating: 1, count: 16), 10, 4, (1440, 900),
         "(()=>{const S=[16843009,16843009,16843009,16843009],HC=10,DM=4,DESK=false,SW=1440,SH=900;"),
        (Array(0...15), 10, 4, (1440, 900),
         "(()=>{const S=[50462976,117835012,185207048,252579084],HC=10,DM=4,DESK=false,SW=1440,SH=900;"),
        ([200, 237, 18, 55, 92, 129, 166, 203, 240, 21, 58, 95, 132, 169, 206, 243], 6, 4, (1728, 1117),
         "(()=>{const S=[923987400,3416686940,1597642224,4090407300],HC=6,DM=4,DESK=false,SW=1728,SH=1117;"),
        ([0, 5, 0, 0, 0, 2, 0, 0, 0, 7, 0, 0, 9, 9, 9, 9], 16, 8, (2560, 1440),
         "(()=>{const S=[1280,512,1792,151587081],HC=16,DM=8,DESK=false,SW=2560,SH=1440;"),
    ]

    func testTraitsMatchTheRustValues() {
        for f in fixed {
            let t = Fingerprint.traits(f.seed)
            XCTAssertEqual(t.cores, f.cores, "\(f.seed)")
            XCTAssertEqual(t.memory, f.memory, "\(f.seed)")
            XCTAssertEqual(t.screen.0, f.screen.0, "\(f.seed)")
            XCTAssertEqual(t.screen.1, f.screen.1, "\(f.seed)")
        }
    }

    func testScriptStartsLikeTheRustScriptAndCarriesTheBody() {
        for f in fixed {
            let js = Fingerprint.script(f.seed, desktop: false)
            XCTAssertTrue(js.hasPrefix(f.head + Fingerprint.body), "\(f.seed)")
            XCTAssertTrue(js.hasSuffix("})();"))
        }
        XCTAssertTrue(Fingerprint.script(fixed[0].seed, desktop: true).contains("DESK=true"))
    }

    func testBodyIsIdenticalToTheRustBody() throws {
        // #filePath is ios/WispTests/FingerprintTests.swift; the simulator can read the checkout.
        let rs = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("src/fingerprint.rs")
        guard let src = try? String(contentsOf: rs, encoding: .utf8) else { throw XCTSkip("src/fingerprint.rs not readable here") }
        let open = try XCTUnwrap(src.range(of: "const BODY: &str = r#\""))
        let close = try XCTUnwrap(src.range(of: "\"#;", range: open.upperBound..<src.endIndex))
        XCTAssertEqual(String(src[open.upperBound..<close.lowerBound]), Fingerprint.body)
    }

    func testDifferentSeedsGiveDifferentScripts() {
        XCTAssertNotEqual(Fingerprint.script([UInt8](repeating: 1, count: 16), desktop: false),
                          Fingerprint.script([UInt8](repeating: 2, count: 16), desktop: false))
        XCTAssertEqual(Fingerprint.script(fixed[2].seed, desktop: false), Fingerprint.script(fixed[2].seed, desktop: false))
    }

    func testUserScriptRunsAtDocumentStartInAllFrames() {
        let u = Fingerprint.userScript(fixed[1].seed, desktop: false)
        XCTAssertEqual(u.injectionTime, .atDocumentStart)
        XCTAssertFalse(u.isForMainFrameOnly)
    }

    func testSeedIsKeptPerProfileSurvivesRenameAndGoesWithDelete() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-fp-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let p = Profiles(root: root)
        try p.create("a"); try p.create("b")
        let a = try p.fingerprintSeed("a")
        XCTAssertEqual(a.count, 16)
        XCTAssertEqual(try p.fingerprintSeed("a"), a, "made once")
        XCTAssertNotEqual(try p.fingerprintSeed("b"), a, "another profile gets another seed")
        XCTAssertEqual(try Data(contentsOf: root.appendingPathComponent("a/fp_seed")), Data(a), "same file as desktop")
        XCTAssertTrue(p.rename("a", "z"))
        XCTAssertEqual(try p.fingerprintSeed("z"), a, "survives rename")
        p.delete("z")
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("z/fp_seed").path))
        XCTAssertThrowsError(try p.fingerprintSeed("../x"))
    }
}

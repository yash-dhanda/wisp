import Compression
import Foundation
import zlib

/// One profile as a zip file, to move it to another phone: its settings, history, device look and proxy address. The same
/// entries as Android's ProfileBundle.kt, so each app reads the other's. Like there, no logins and no proxy password go
/// into it. Entry names are looked up in a fixed list, never used as paths.
enum ProfileFile {
    /// Android refuses a file with a bigger entry, or with more entries.
    static let entryMax = 1 << 20
    static let entriesMax = 32

    struct Bad: LocalizedError {
        var errorDescription: String? { "This is not a wisp profile file." }
    }

    private static func crc(_ d: Data) -> UInt32 {
        d.withUnsafeBytes { UInt32(crc32(0, $0.bindMemory(to: Bytef.self).baseAddress, uInt($0.count))) }
    }

    /// Stored, not packed, with every size ahead of its entry.
    static func zip(_ entries: [(String, Data)]) -> Data {
        var out = Data(), list = Data()
        func put(_ d: inout Data, _ v: Int, _ bytes: Int) { for i in 0..<bytes { d.append(UInt8(truncatingIfNeeded: v >> (8 * i))) } }
        for (name, body) in entries {
            let n = Data(name.utf8), at = out.count
            var head = Data()
            // version, flags, method, time, date (1 Jan 1980), checksum, packed size, size, name length, extra length
            for (v, b) in [(20, 2), (0, 2), (0, 2), (0, 2), (33, 2), (Int(crc(body)), 4), (body.count, 4), (body.count, 4), (n.count, 2), (0, 2)] {
                put(&head, v, b)
            }
            put(&out, 0x04034b50, 4)
            out += head + n + body
            put(&list, 0x02014b50, 4)
            put(&list, 20, 2)
            list += head
            for (v, b) in [(0, 2), (0, 2), (0, 2), (0, 4), (at, 4)] { put(&list, v, b) } // comment, disk, attributes, where
            list += n
        }
        let at = out.count
        out += list
        put(&out, 0x06054b50, 4)
        for (v, b) in [(0, 2), (0, 2), (entries.count, 2), (entries.count, 2), (list.count, 4), (at, 4), (0, 2)] { put(&out, v, b) }
        return out
    }

    /// The entries by name, whole and checked. Throws for anything else.
    static func entries(_ file: Data) throws -> [String: Data] {
        let d = [UInt8](file)
        func num(_ at: Int, _ bytes: Int) throws -> Int {
            guard at >= 0, at + bytes <= d.count else { throw Bad() }
            return (0..<bytes).reduce(0) { $0 | Int(d[at + $1]) << (8 * $1) }
        }
        // The list of entries is found from the end: what Android writes has the sizes only there.
        guard d.count >= 22, d.count <= entriesMax * (entryMax + 1024),
              let end = stride(from: d.count - 22, through: max(0, d.count - 22 - 0xFFFF), by: -1)
                .first(where: { (try? num($0, 4)) == 0x06054b50 }) else { throw Bad() }
        let count = try num(end + 10, 2)
        var at = try num(end + 16, 4)
        guard count <= entriesMax else { throw Bad() }
        var got: [String: Data] = [:]
        for _ in 0..<count {
            guard try num(at, 4) == 0x02014b50 else { throw Bad() }
            let method = try num(at + 10, 2), sum = try num(at + 16, 4), packed = try num(at + 20, 4), size = try num(at + 24, 4)
            let nameLength = try num(at + 28, 2), local = try num(at + 42, 4)
            guard size <= entryMax, at + 46 + nameLength <= d.count, try num(local, 4) == 0x04034b50 else { throw Bad() }
            let name = String(decoding: d[at + 46..<at + 46 + nameLength], as: UTF8.self)
            let start = local + 30 + (try num(local + 26, 2)) + (try num(local + 28, 2))
            guard start + packed <= d.count else { throw Bad() }
            var body = Data(d[start..<start + packed])
            if method == 8 { body = try inflate(body, size) } else if method != 0 { throw Bad() }
            guard body.count == size, crc(body) == UInt32(sum) else { throw Bad() }
            got[name] = body
            at += 46 + nameLength + (try num(at + 30, 2)) + (try num(at + 32, 2))
        }
        return got
    }

    /// Raw DEFLATE, never to more than the entry says it holds.
    private static func inflate(_ packed: Data, _ size: Int) throws -> Data {
        var out = [UInt8](repeating: 0, count: size + 1)
        let n = packed.withUnsafeBytes { p -> Int in
            guard let from = p.bindMemory(to: UInt8.self).baseAddress else { return 0 }
            return compression_decode_buffer(&out, size + 1, from, p.count, nil, COMPRESSION_ZLIB)
        }
        guard n == size else { throw Bad() }
        return Data(out[0..<n])
    }
}

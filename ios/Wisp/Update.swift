import Foundation

/// The newest iPhone build the download site lists.
struct Release: Equatable {
    let version: String
    let file: String
    let sha256: String
}

/// "0.1.10" as [0, 1, 10], or nil when it is not dotted numbers.
func versionParts(_ v: String) -> [Int]? {
    let t = plainVersion(v)
    guard t.wholeMatch(of: #/[0-9]{1,6}(\.[0-9]{1,6}){0,5}/#) != nil else { return nil }
    return t.split(separator: ".").compactMap { Int($0) }
}

/// Without the spaces and the "v" some lists put in front.
private func plainVersion(_ v: String) -> String {
    let t = v.trimmingCharacters(in: .whitespacesAndNewlines)
    return t.hasPrefix("v") ? String(t.dropFirst()) : t
}

/// Whether `remote` is newer than `local`, comparing each number (so 0.1.10 is newer than 0.1.9). False when either is unreadable.
func isNewer(_ remote: String, than local: String) -> Bool {
    guard var a = versionParts(remote), var b = versionParts(local) else { return false }
    while a.count < b.count { a.append(0) } // a missing part is a zero
    while b.count < a.count { b.append(0) }
    return b.lexicographicallyPrecedes(a)
}

/// The site's list could not be read, or its iPhone entry is odd.
struct UnreadableList: Error {}

/// The "ios" entry of releases.json, or nil when no iPhone version is published. The version must be dotted numbers,
/// the file a plain name ending in .ipa (it is part of an address, so no slashes), the hash 64 hex digits.
func parseRelease(_ data: Data) throws -> Release? {
    guard let list = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw UnreadableList() }
    guard let found = list["ios"] else { return nil }
    let entry = found as? [String: Any] ?? [:]
    func field(_ key: String) -> String { (entry[key] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines) }
    let version = field("version"), file = field("file"), sha = field("sha256").lowercased()
    guard versionParts(version) != nil, file.wholeMatch(of: #/[A-Za-z0-9][A-Za-z0-9._-]{0,80}\.ipa/#) != nil,
          sha.wholeMatch(of: #/[0-9a-f]{64}/#) != nil else { throw UnreadableList() }
    return Release(version: plainVersion(version), file: file, sha256: sha)
}

private let listMax = 65_536 // bytes; the real list is about one thousand

/// Ask the site for its list. The request says nothing about the user, the phone or the installed version: iOS would
/// otherwise add its languages and wisp's version. No cookies, nothing kept, and not followed to another address.
func fetchRelease(from site: URL) async throws -> Release? {
    let config = URLSessionConfiguration.ephemeral
    config.timeoutIntervalForRequest = 15
    config.timeoutIntervalForResource = 30
    config.httpAdditionalHeaders = ["User-Agent": "wisp", "Accept-Language": "*"]
    config.httpCookieStorage = nil
    config.urlCache = nil
    config.urlCredentialStorage = nil
    let session = URLSession(configuration: config, delegate: StayPut(), delegateQueue: nil)
    defer { session.invalidateAndCancel() }
    let (bytes, response) = try await session.bytes(from: site.appendingPathComponent("releases.json"))
    guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw UnreadableList() }
    var data = Data()
    for try await byte in bytes {
        data.append(byte)
        if data.count > listMax { throw UnreadableList() }
    }
    return try parseRelease(data)
}

private final class StayPut: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest) async -> URLRequest? { nil }
}

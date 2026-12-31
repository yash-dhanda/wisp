import Foundation

/// A cookie as cookie files and shared profiles hold one. `domain` has no leading dot; a `hostOnly` cookie
/// goes to that host alone, others to its subdomains too. `expires` is in seconds since 1970, 0 for a
/// session cookie. `sameSite` is "lax", "strict", "none" or "".
struct WebCookie: Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    var name: String
    var value: String
    var domain: String
    var hostOnly: Bool
    var path = "/"
    var expires: Int64 = 0
    var secure = false
    var httpOnly = false
    var sameSite = ""

    /// Never the value: it is a login.
    var description: String { "WebCookie(\(name) for \(domain)\(path))" }
    var debugDescription: String { description }
}

let cookiesMax = 5000

private func validHost(_ host: String) -> Bool {
    host.utf8.count <= 253 && host.range(of: "^[a-z0-9_]([a-z0-9_-]{0,61}[a-z0-9_])?(\\.[a-z0-9_]([a-z0-9_-]{0,61}[a-z0-9_])?)*\\z", options: .regularExpression) != nil
}

/// A cookie from someone else is checked before WebKit sees it: no control characters, no `;` that would add attributes.
func validCookie(_ c: WebCookie) -> Bool {
    func clean(_ s: String) -> Bool { !s.unicodeScalars.contains { $0.value < 0x20 || $0.value == 0x7f || $0 == ";" } }
    return (1...4096).contains(c.name.unicodeScalars.count + c.value.unicodeScalars.count)
        && clean(c.name) && !c.name.contains("=") && clean(c.value) && validHost(c.domain)
        && c.path.hasPrefix("/") && c.path.utf8.count <= 1024 && clean(c.path)
        && ["", "lax", "strict", "none"].contains(c.sameSite)
}

private func sameSiteWord(_ s: String?) -> String {
    switch s?.trimmingCharacters(in: .whitespaces).lowercased() {
    case "lax": return "lax"
    case "strict": return "strict"
    case "none", "no_restriction": return "none"
    default: return ""
    }
}

/// Cookies the user pasted: JSON from a cookie extension (Cookie-Editor, EditThisCookie, a Playwright storage
/// state), a Netscape cookies.txt, or a plain `a=1; b=2` line, which belongs to `site` ("https://www.example.com").
/// Such a line does not say more, so its cookies go to the whole site, with and without www, and to an http://
/// site as they are. Expired and broken ones are left out. Same rules as desktop and Android.
let cookieTextMaxBytes = 16 * 1024 * 1024

func parseCookieText(_ text: String, site: String?, now: Int64) -> [WebCookie] {
    guard text.utf8.count <= cookieTextMaxBytes else { return [] }
    var t = text.trimmingCharacters(in: .whitespacesAndNewlines)
    if t.hasPrefix("\u{feff}") { t.removeFirst() }
    let got: [WebCookie]
    if t.hasPrefix("[") || t.hasPrefix("{") {
        got = fromExtension(t)
    } else if t.split(whereSeparator: \.isNewline).contains(where: { $0.filter { $0 == "\t" }.count >= 6 }) {
        got = t.split(whereSeparator: \.isNewline).compactMap { fromNetscape(String($0)) }
    } else if let site, let parts = URLComponents(string: site), let host = parts.host?.lowercased(), !host.isEmpty, t.contains("=") {
        let ip = host.range(of: "^[0-9.]+\\z", options: .regularExpression) != nil || host.contains(":")
        let bare = host.hasPrefix("www.") && host.dropFirst(4).contains(".") ? String(host.dropFirst(4)) : host
        let line = t.hasPrefix("Cookie:") ? String(t.dropFirst(7)) : t
        got = line.split(whereSeparator: { $0 == ";" || $0.isNewline }).compactMap { pair in
            guard let eq = pair.firstIndex(of: "=") else { return nil }
            let name = pair[..<eq].trimmingCharacters(in: .whitespaces)
            guard !name.isEmpty else { return nil }
            let alone = ip || name.hasPrefix("__Host-") // the browser takes these for one host only
            return WebCookie(name: name, value: pair[pair.index(after: eq)...].trimmingCharacters(in: .whitespaces),
                             domain: alone ? host : bare, hostOnly: alone,
                             secure: parts.scheme?.lowercased() != "http" || name.hasPrefix("__"))
        }
    } else {
        got = []
    }
    var seen: Set<[String]> = []
    return Array(got.filter { validCookie($0) && ($0.expires == 0 || $0.expires > now) && seen.insert([$0.name, $0.domain, $0.path]).inserted }.prefix(cookiesMax))
}

private func seconds(_ d: Double) -> Int64 { d.isFinite ? Int64(min(max(d, 0), 253_402_300_799)) : 0 }

private func fromNetscape(_ line: String) -> WebCookie? {
    let httpOnly = line.hasPrefix("#HttpOnly_")
    if line.hasPrefix("#") && !httpOnly { return nil }
    let f = (httpOnly ? String(line.dropFirst(10)) : line).split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
    guard f.count >= 7 else { return nil }
    return WebCookie(name: f[5], value: f[6], domain: String(f[0].drop { $0 == "." }).lowercased(), hostOnly: f[1].uppercased() != "TRUE",
                     path: f[2], expires: seconds(Double(f[4]) ?? 0), secure: f[3].uppercased() == "TRUE", httpOnly: httpOnly)
}

private func fromExtension(_ text: String) -> [WebCookie] {
    guard let root = try? JSONSerialization.jsonObject(with: Data(text.utf8)) else { return [] }
    let list = (root as? [Any]) ?? ((root as? [String: Any])?["cookies"] as? [Any]) ?? []
    return list.compactMap { item in
        guard let m = item as? [String: Any], let raw = (m["domain"] as? String)?.lowercased(), let name = m["name"] as? String,
              let value = m["value"] as? String else { return nil }
        let until = ((m["expirationDate"] ?? m["expires"]) as? NSNumber)?.doubleValue ?? 0
        return WebCookie(name: name, value: value, domain: String(raw.drop { $0 == "." }),
                         hostOnly: m["hostOnly"] as? Bool ?? !raw.hasPrefix("."), path: m["path"] as? String ?? "/",
                         expires: m["session"] as? Bool == true ? 0 : seconds(until), secure: m["secure"] as? Bool == true,
                         httpOnly: m["httpOnly"] as? Bool == true, sameSite: sameSiteWord(m["sameSite"] as? String))
    }
}

// What WebKit takes and gives. A leading dot on the domain is how it says "and its subdomains".
func httpCookie(_ c: WebCookie) -> HTTPCookie? {
    var p: [HTTPCookiePropertyKey: Any] = [.name: c.name, .value: c.value, .domain: c.hostOnly ? c.domain : "." + c.domain, .path: c.path]
    if c.secure { p[.secure] = "TRUE" }
    if c.httpOnly { p[HTTPCookiePropertyKey("HttpOnly")] = "TRUE" }
    if c.expires > 0 { p[.expires] = Date(timeIntervalSince1970: TimeInterval(c.expires)) }
    if c.sameSite == "lax" { p[.sameSitePolicy] = HTTPCookieStringPolicy.sameSiteLax }
    if c.sameSite == "strict" { p[.sameSitePolicy] = HTTPCookieStringPolicy.sameSiteStrict }
    return HTTPCookie(properties: p)
}

func webCookie(_ h: HTTPCookie) -> WebCookie {
    let wide = h.domain.hasPrefix(".")
    let policy = h.sameSitePolicy
    return WebCookie(name: h.name, value: h.value, domain: String(h.domain.drop { $0 == "." }).lowercased(), hostOnly: !wide, path: h.path,
                     expires: h.expiresDate.map { Int64($0.timeIntervalSince1970) } ?? 0, secure: h.isSecure, httpOnly: h.isHTTPOnly,
                     sameSite: policy == .sameSiteLax ? "lax" : policy == .sameSiteStrict ? "strict" : "")
}

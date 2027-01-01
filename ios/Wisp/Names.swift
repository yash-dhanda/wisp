import Foundation

let home = "https://duckduckgo.com"
let google = "https://www.google.com"
private let bangs = [
    "yt": "https://www.youtube.com/results?search_query=", "gh": "https://github.com/search?q=",
    "w": "https://en.wikipedia.org/w/index.php?search=", "r": "https://www.reddit.com/search/?q=",
    "maps": "https://www.google.com/maps/search/", "amz": "https://www.amazon.com/s?k=",
    "g": "https://www.google.com/search?q=", "ddg": "https://duckduckgo.com/?q=",
]

/// Profile names double as folder names, so this is also the path guard. Same rule as desktop and Android.
func validName(_ s: String) -> Bool {
    let scalars = s.unicodeScalars
    return (1...64).contains(scalars.count) && scalars.allSatisfy { c in
        switch c {
        case "a"..."z", "A"..."Z", "0"..."9", "-", "_": return true
        default: return false
        }
    }
}

/// "work" W, "side-project" SP, "shop-01" S1: the desktop sidebar's rule, so a profile looks the same everywhere.
func initials(_ n: String) -> String {
    let parts = n.split(whereSeparator: { $0 == "-" || $0 == "_" }).map(String.init)
    guard let a = parts.first else { return String(n.prefix(1)).uppercased() }
    var second = ""
    if parts.count > 1 {
        let b = parts[1]
        if b.allSatisfy({ $0.isASCII && $0.isNumber }) {
            let trimmed = String(b.drop(while: { $0 == "0" }))
            second = String((trimmed.isEmpty ? "0" : trimmed).suffix(2))
        } else {
            second = String(b.prefix(1))
        }
    }
    return (String(a.prefix(1)) + second).uppercased()
}

/// Every colour holds white text at 4.5:1 or better. Same list and hash (FNV-1a over UTF-16) as desktop and Android.
let avatarColours: [UInt32] = [
    0x0F6CBD, 0x6B4CBA, 0xA43B8F, 0xC0392B, 0x9A5700,
    0x0B7A58, 0x00749E, 0x5B6B00, 0x8A4B2D, 0x4558D6,
]

func avatarColour(_ n: String) -> UInt32 {
    var h: UInt32 = 2_166_136_261
    for u in n.utf16 { h = (h ^ UInt32(u)) &* 16_777_619 }
    return avatarColours[Int(h % UInt32(avatarColours.count))]
}

private let queryAllowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~")

/// What the address box loads: a URL as typed, a host made into https, or a search.
func addressOf(_ input: String, google useGoogle: Bool = false) -> String? {
    let v = input.trimmingCharacters(in: .whitespacesAndNewlines)
    if v.isEmpty { return nil }
    func query(_ words: String) -> String { words.addingPercentEncoding(withAllowedCharacters: queryAllowed) ?? words }
    // "!yt cats" searches that site; an unknown bang is an ordinary search.
    if v.hasPrefix("!") {
        let parts = v.dropFirst().split(separator: " ", maxSplits: 1)
        if parts.count == 2, let base = bangs[parts[0].lowercased()] {
            return base + query(parts[1].trimmingCharacters(in: .whitespaces))
        }
    }
    if v.contains("://") || v.hasPrefix("about:") { return v }
    let localhost = v.hasPrefix("localhost")
    if v.contains(where: { $0.isWhitespace }) || !(v.contains(".") || localhost) {
        return (useGoogle ? google + "/search?q=" : home + "/?q=") + query(v)
    }
    return (localhost ? "http://" : "https://") + v
}

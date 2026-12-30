import Foundation
import Network

/// The host of a URL with a `scheme://` part, lowercased, without port, user or trailing dot. As Android's hostOf.
func hostOf(_ url: String) -> String? {
    guard let i = url.range(of: "://") else { return nil }
    let authority = url[i.upperBound...].prefix { !"/?#".contains($0) }
    let hostPort = authority.split(separator: "@", omittingEmptySubsequences: false).last ?? ""
    var host = hostPort.hasPrefix("[") ? hostPort.dropFirst().prefix { $0 != "]" } : hostPort.prefix { $0 != ":" }
    while host.hasSuffix(".") { host = host.dropLast() }
    return host.lowercased()
}

private let secondLevel: Set<String> = ["co", "com", "net", "org", "gov", "edu", "ac", "go", "ne", "or", "gob", "gen", "firm", "ind"]

/// A host's site: its last two labels, or three under a country's co.uk, com.br and the like. The same fixed set as Android.
func siteOf(_ host: String) -> String {
    if isLiteral(host) { return host }
    let parts = host.split(separator: ".", omittingEmptySubsequences: false)
    let n = parts.count > 2 && parts.last!.count == 2 && secondLevel.contains(String(parts[parts.count - 2])) ? 3 : 2
    return parts.count <= n ? host : parts.suffix(n).joined(separator: ".")
}

/// An IP address, not a name.
func isLiteral(_ host: String) -> Bool {
    host.contains(":") || host.range(of: #"^\d{1,3}(\.\d{1,3}){3}$"#, options: .regularExpression) != nil
}

/// Names that only the network the phone is on can know: a router, a printer.
func isLocalName(_ name: String) -> Bool {
    !name.contains(".") || [".local", ".lan", ".home", ".internal", ".home.arpa", ".localhost"].contains { name.hasSuffix($0) }
}

/// Looks up a site's addresses for a connection straight out. Any thread.
protocol NameLookup: AnyObject {
    /// Addresses, never names, with one exception: a name only the phone's own network can know (`isLocalName`) comes
    /// back as it is, as `.name`, for the system to find. Empty when the name does not exist or the service blocks it;
    /// throws DnsFailure when the service itself failed. It must never ask the phone's DNS instead.
    func addresses(of host: String) async throws -> [NWEndpoint.Host]
}

/// The DNS service itself failed: not the same as a name that does not exist.
struct DnsFailure: LocalizedError, Equatable {
    let message: String
    var errorDescription: String? { message }
    init(_ message: String) { self.message = message }
}

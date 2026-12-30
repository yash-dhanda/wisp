import Foundation

/// Who looks names up for profiles without a proxy: one setting for the whole app.
extension Hub {
    /// The saved service, ready to use, or nil for the phone's own DNS.
    static func savedLookup(_ profiles: Profiles) -> NameLookup? {
        do { return try profiles.dns().map { Doh($0) } } catch { return LostDns() }
    }

    /// For HubState.dns.
    var dnsNow: String? { lookup.map { ($0 as? Doh)?.url ?? "" } }

    /// Look names up at this DNS over HTTPS address (see `dnsUrl`), or nil for the phone's own DNS. Returns why not, or nil.
    func setDns(_ url: String?) -> String? {
        var clean: String?
        if let url {
            clean = dnsUrl(url)
            if clean == nil { return "Type an address like dns.example.com or https://dns.example.com/dns-query." }
        }
        do { try profiles.setDns(clean) } catch { return "Could not save: \(error.localizedDescription)" }
        if clean != dnsNow { lookup = clean.map { Doh($0) } } // the same one again: what it knows is kept
        publish()
        return nil
    }
}

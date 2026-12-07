import Network

extension ProxySettings {
    /// What `WKWebsiteDataStore.proxyConfigurations` and `URLSessionConfiguration.proxyConfigurations`
    /// take: nothing without a proxy, else the one proxy. Settings that cannot be used throw; they are
    /// never turned into "no proxy". Failover to a direct connection stays off (it is the default, set
    /// here so that nobody has to know), so a proxy that is down means pages that do not load, not
    /// pages that go out without it.
    func configurations() throws -> [ProxyConfiguration] {
        if kind == .none { return [] }
        let p = try validated()
        guard let port = UInt16(exactly: p.port).flatMap({ NWEndpoint.Port(rawValue: $0) }) else { throw ProxyError.portBad }
        let endpoint = NWEndpoint.hostPort(host: NWEndpoint.Host(p.host), port: port)
        var c = p.kind == .http ? ProxyConfiguration(httpCONNECTProxy: endpoint) : ProxyConfiguration(socksv5Proxy: endpoint)
        c.allowFailover = false
        if !p.user.isEmpty { c.applyCredential(username: p.user, password: p.pass) }
        return [c]
    }
}

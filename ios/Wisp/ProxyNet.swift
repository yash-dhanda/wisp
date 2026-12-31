import Foundation
import Network
import WebKit

/// The system's form of a proxy. `allowFailover` stays false: when the proxy does not answer, requests fail.
func proxyConfiguration(_ spec: ProxySpec) -> ProxyConfiguration? {
    guard spec.kind != .none, let port = NWEndpoint.Port(rawValue: UInt16(clamping: spec.port)), port.rawValue != 0 else { return nil }
    let endpoint = NWEndpoint.hostPort(host: NWEndpoint.Host(spec.host), port: port)
    var c = spec.kind == .socks5 ? ProxyConfiguration(socksv5Proxy: endpoint) : ProxyConfiguration(httpCONNECTProxy: endpoint)
    if !spec.user.isEmpty { c.applyCredential(username: spec.user, password: spec.pass) }
    c.allowFailover = false
    return c
}

/// Load a small public page through the proxy, once: does it answer, and how fast? The sites are Android's.
/// The request is made with the proxy's configuration and no fallback, so it never goes out directly.
func testProxy(_ spec: ProxySpec) async -> (ok: Bool, message: String) {
    guard let proxy = proxyConfiguration(spec) else { return (false, "Choose HTTP or SOCKS5 first.") }
    let config = URLSessionConfiguration.ephemeral
    config.proxyConfigurations = [proxy]
    config.timeoutIntervalForRequest = 10
    let session = URLSession(configuration: config)
    defer { session.invalidateAndCancel() }
    for site in ["https://example.com", "https://www.gstatic.com"] {
        var request = URLRequest(url: URL(string: site)!)
        request.httpMethod = "HEAD"
        let start = Date()
        do {
            _ = try await session.data(for: request)
            return (true, "Connected in \(Int(Date().timeIntervalSince(start) * 1000)) ms")
        } catch {
            // The system's own words for a failed proxy ("bad URL", for one) only mislead.
        }
    }
    return (false, "No page loaded through it. Check the kind, host, port, user name and password.")
}

/// What WebKit has a switch for and must be off with a proxy: WebTransport, which sends UDP straight to the other end;
/// the measurement of clicks on ad links, which asks the page's site for a key and later sends reports over connections
/// that know no proxy; and sharing, which hands an address to other apps and to iOS, which fetch a preview their own way.
private let aroundProxy: Set = ["WebTransportEnabled", "PrivateClickMeasurementEnabled", "WebShareEnabled"]

/// WebRTC sends UDP straight to the other end too. Turns it and `aroundProxy` off. These are WebKit's own switches,
/// which are not part of the public API: an App Store build could not use them. False when this iOS does not let
/// wisp turn them off, and then a proxied profile loads nothing.
/// `proxied` false: for a profile that only has WebRTC off, where no proxy is to be got round.
func turnOffDirectUDP(_ preferences: WKPreferences, proxied: Bool = true) -> Bool {
    let rtc = NSSelectorFromString("_setPeerConnectionEnabled:")
    let list = NSSelectorFromString("_features")
    let set = NSSelectorFromString("_setEnabled:forFeature:")
    let type: AnyObject = WKPreferences.self
    guard preferences.responds(to: rtc), preferences.responds(to: set), type.responds(to: list),
          let features = type.perform(list)?.takeUnretainedValue() as? [NSObject] else { return false }
    preferences.setValue(false, forKey: "peerConnectionEnabled")
    // An iOS without one of them has nothing to turn off.
    typealias SetFeature = @convention(c) (AnyObject, Selector, Bool, AnyObject) -> Void
    let setFeature = unsafeBitCast(preferences.method(for: set), to: SetFeature.self)
    let off = proxied ? aroundProxy : ["WebTransportEnabled"]
    for feature in features where off.contains(feature.value(forKey: "key") as? String ?? "") {
        setFeature(preferences, set, false, feature)
    }
    return true
}

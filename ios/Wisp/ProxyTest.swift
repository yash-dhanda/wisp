import Foundation
import Network

enum ProxyTestResult: Equatable {
    case connected(ms: Int)
    case failed(String)

    var text: String {
        switch self {
        case .connected(let ms): "Connected in \(ms) ms"
        case .failed(let why): why
        }
    }
}

/// The Test button: one request to a public page, through the proxy and nothing else.
enum ProxyTest {
    /// A few lines of plain text, over https so that an HTTP proxy has to open a real tunnel.
    static let page = URL(string: "https://www.cloudflare.com/cdn-cgi/trace")!
    static let seconds = 10

    static func run(_ settings: ProxySettings, page: URL = ProxyTest.page) async -> ProxyTestResult {
        let proxies: [ProxyConfiguration]
        do { proxies = try settings.configurations() } catch { return .failed(error.localizedDescription) }
        if proxies.isEmpty { return .failed("Choose HTTP or SOCKS5 first.") }
        // A session of its own: no cookies, no cache, and only these proxies (failover to direct is off).
        let c = URLSessionConfiguration.ephemeral
        c.proxyConfigurations = proxies
        c.urlCache = nil
        c.requestCachePolicy = .reloadIgnoringLocalCacheData
        c.waitsForConnectivity = false
        c.timeoutIntervalForRequest = TimeInterval(seconds)
        c.timeoutIntervalForResource = TimeInterval(seconds)
        let session = URLSession(configuration: c)
        defer { session.finishTasksAndInvalidate() }
        let start = ContinuousClock.now
        do {
            let (_, response) = try await session.data(from: page)
            let d = start.duration(to: .now)
            let ms = Int(d.components.seconds) * 1000 + Int(d.components.attoseconds / 1_000_000_000_000_000)
            return outcome(status: (response as? HTTPURLResponse)?.statusCode, ms: ms)
        } catch {
            return .failed(explain(error, settings))
        }
    }

    /// A response came back through the proxy: say what it means.
    static func outcome(status: Int?, ms: Int) -> ProxyTestResult {
        switch status {
        case 407?: .failed("The proxy refused the login (407). Check the username and password, or try SOCKS5.")
        case let s? where s >= 400: .failed("Connected through the proxy, but the test page answered \(s).")
        default: .connected(ms: ms)
        }
    }

    /// Why a request through the proxy failed. What the errors really look like was checked against local
    /// HTTP CONNECT and SOCKS5 proxies on macOS: a refused login is POSIX error 80 (EAUTH), a SOCKS5 proxy
    /// that wants a login and got none is "bad URL", and an HTTP proxy that wants one and got none leaves
    /// the request hanging until the time is up.
    static func explain(_ error: Error, _ p: ProxySettings) -> String {
        let at = "\(p.host):\(p.port)"
        let ns = error as NSError
        if ns.domain == NSPOSIXErrorDomain, ns.code == Int(POSIXErrorCode.EAUTH.rawValue) {
            return "The proxy refused the login. Check the username and password."
        }
        guard let e = error as? URLError else { return error.localizedDescription }
        switch e.code {
        case .timedOut:
            return "No answer from \(at) within \(seconds) seconds." + (p.user.isEmpty ? " A proxy that needs a login may leave you waiting: try adding one." : "")
        case .badURL: return "The proxy would not take the connection. If it needs a login, add a username and password."
        case .cannotConnectToHost, .networkConnectionLost: return "Could not connect to \(at). Check the host, the port and the kind."
        case .cannotFindHost, .dnsLookupFailed: return "Could not find \(p.host). Check the spelling."
        case .notConnectedToInternet, .dataNotAllowed: return "This iPhone is offline."
        case .userAuthenticationRequired: return "The proxy refused the login. Check the username and password."
        case .secureConnectionFailed, .serverCertificateUntrusted, .serverCertificateHasBadDate,
             .serverCertificateHasUnknownRoot, .serverCertificateNotYetValid:
            return "Reached \(at), but the secure connection to the test page failed (\(e.localizedDescription))."
        case .cancelled: return "Cancelled."
        default: return e.localizedDescription
        }
    }
}

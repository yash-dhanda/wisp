import UIKit
import WebKit

/// Where the hub meets `SessionCookies`: nothing reads a profile's cookies, and no page of it loads, before they are back.
extension Hub {
    /// Once, when the hub is made. A page that is awake may not be for much longer.
    func startCookies() {
        NotificationCenter.default.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                for l in self.live.values { self.keepCookies(l.view.configuration.websiteDataStore) }
            }
        }
    }

    /// A profile's store with its cookies in it, for whatever reads or writes them.
    func cookieStore(for name: String) async throws -> WKWebsiteDataStore {
        let store = try dataStore(for: name)
        await sessionCookies.coming(store)?.value
        return store
    }

    /// Write down what a store holds, and keep it until that is done.
    func keepCookies(_ store: WKWebsiteDataStore) {
        Task { [sessionCookies] in await sessionCookies.keep(store) }
    }

    /// Run `then` once a new page's store has its cookies. When they cannot be put back it runs all the same.
    func afterCookies(_ name: String, _ l: Live, _ store: WKWebsiteDataStore, then: @escaping () -> Void) {
        guard let coming = sessionCookies.coming(store) else { return then() }
        l.filling = true
        Task {
            await coming.value
            l.filling = false
            if live[name] === l { then() }
        }
    }
}

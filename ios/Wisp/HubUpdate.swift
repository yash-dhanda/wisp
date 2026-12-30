import UIKit

/// What a check found, in the words Settings shows.
enum UpdateAnswer: Equatable {
    case newer(String), current, unpublished, failed

    var text: String {
        switch self {
        case .newer(let version): "wisp \(version) is out"
        case .current: "wisp is up to date"
        case .unpublished: "No iPhone version is published yet"
        case .failed: "Could not check"
        }
    }
}

/// Whether a newer wisp is out: asked shortly after the start, then every 12 hours. iOS does not let an app install an
/// update, so all it does is say so. wisp's own request, not a profile's: it goes straight out on purpose, and the
/// setting turns it off.
@MainActor
final class UpdateCheck: ObservableObject {
    nonisolated static let downloads = URL(string: "https://browser.yashnas.xyz/")!
    nonisolated static var installedVersion: String { Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "" }
    private static let every: TimeInterval = 12 * 60 * 60

    /// A version newer than this one, once a check found it.
    @Published private(set) var release: Release?
    @Published private(set) var on: Bool
    @Published private var dismissed: String?
    /// The version to tell the user about, unless they dismissed it since the start.
    var notice: String? { release?.version == dismissed ? nil : release?.version }

    // Tests give their own.
    var site = downloads
    var installed = installedVersion
    var now: () -> Date = Date.init
    var pause: (TimeInterval) async throws -> Void = { try await Task.sleep(for: .seconds($0)) }

    private let profiles: Profiles
    private var due: Date?   // the next check; nil until started
    private var timer: Task<Void, Never>?
    private var watch: NSObjectProtocol?

    init(profiles: Profiles) {
        self.profiles = profiles
        on = profiles.setting("no_update_check") != 1
    }

    deinit {
        timer?.cancel()
        if let watch { NotificationCenter.default.removeObserver(watch) }
    }

    func start() {
        guard due == nil else { return }
        due = now() + 4
        wait()
        // A phone that slept through the timer: ask when wisp is back on screen.
        watch = NotificationCenter.default.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
            Task { await self?.checkIfDue() }
        }
    }

    private func wait() {
        timer?.cancel()
        guard on, let due else { return }
        let left = max(0, due.timeIntervalSince(now()))
        timer = Task { [weak self, pause] in
            guard (try? await pause(left)) != nil else { return }
            Task { await self?.checkIfDue() } // on its own: the check sets the next timer, which cancels this one
        }
    }

    func checkIfDue() async {
        guard on, let due else { return }
        let left = due.timeIntervalSince(now())
        // More than 12 hours left: the phone's date was set back.
        if left > 0 && left <= Self.every { return wait() }
        await check()
    }

    /// Ask now. Nil when checks are off, also when they were turned off meanwhile. A failed check changes nothing.
    @discardableResult
    func check() async -> UpdateAnswer? {
        guard on else { return nil }
        if due != nil {
            due = now() + Self.every
            wait()
        }
        do {
            let found = try await fetchRelease(from: site)
            guard on else { return nil }
            release = found.flatMap { isNewer($0.version, than: installed) ? $0 : nil }
            if let release { return .newer(release.version) }
            return found == nil ? .unpublished : .current
        } catch {
            return on ? .failed : nil
        }
    }

    func setOn(_ wanted: Bool) {
        profiles.setSetting("no_update_check", wanted ? nil : 1)
        on = wanted
        if wanted {
            Task { await check() }
        } else {
            timer?.cancel()
            release = nil
        }
    }

    func dismiss() { dismissed = release?.version }

    /// The download page, in the phone's browser.
    func get() { UIApplication.shared.open(site) }
}

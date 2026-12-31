import Foundation

private func plural(_ n: Int, _ what: String, _ many: String? = nil) -> String { "\(n) \(n == 1 ? what : many ?? what + "s")" }

/// Sending profiles to someone and taking them in, one or several. Each profile is encrypted here; the site
/// browser.yashnas.xyz holds the sealed bytes until they are fetched once, and never gets the key (it is in the
/// link, after #). Same flow as Android's `Sharing.kt`.
@MainActor
final class Sharing: ObservableObject {
    /// The link of one profile, or why there is none.
    struct Made: Identifiable, Equatable {
        let profile: String
        var link: String?
        var summary = ""
        var problem: String?
        var id: String { profile }
    }

    struct Out: Equatable {
        var names: [String]
        var links: [Made] = []
        var busy: String?
        var cancelled = false
    }

    /// Links someone sent, one at a time: `got` is what was in this one, waiting for the user's yes.
    struct In: Equatable {
        var number: Int
        var total: Int
        var got: SharedProfile?
        var added: String?
        var problem: String?
        var busy = false
    }

    /// Where shares wait. The tests put a server of their own here.
    var api = URL(string: "https://browser.yashnas.xyz/api/share")!
    /// How long to wait when the server says there were too many requests: it takes 5 new links a minute.
    var pause: Duration = .seconds(15)
    @Published private(set) var out: Out?
    @Published private(set) var incoming: In?

    private let hub: Hub
    private var run: Task<Void, Never>?
    // A closed sheet must not be filled in by work that was still running. One count for each sheet: a link can
    // arrive while links are being made.
    private var round = 0, taking = 0
    /// What cancels each link on screen: the profile, the link's id and its token, and the proxy it went up through.
    private var revoke: [(profile: String, id: String, token: String, went: ProxySpec)] = []
    /// A link to be opened, and the profile it was found in.
    private struct Waiting {
        let link: ShareLinkParts
        let via: String?
        /// That profile's store, which keeps its id when it is renamed.
        let store: UUID?
        let went: ProxySpec
    }
    private var waitingLinks: [Waiting] = []
    private struct Claim {
        let link: ShareLinkParts
        let route: ProxySpec
        let token: String
    }
    private var claim: Claim?
    /// The claim token of each link opened since the app started. The server gives a link to the first token it
    /// sees and frees it for nobody, so another try must say the same one.
    private var tokens: [String: String] = [:]

    init(hub: Hub) { self.hub = hub }

    // MARK: sending

    func start(_ names: [String]) {
        let names = names.filter(hub.profiles.exists)
        guard !names.isEmpty else { return }
        close()
        out = Out(names: names)
    }

    /// Whether any of the chosen profiles has a proxy that could go along.
    var hasProxy: Bool { out?.names.contains(where: hub.proxies.isProxied) ?? false }

    /// One link per profile, made one after another.
    @discardableResult
    func make(_ choice: ShareChoice) -> Task<Void, Never>? {
        guard var o = out, o.busy == nil, o.links.isEmpty else { return run }
        o.busy = "Packing \(o.names[0])..."
        out = o
        let me = round, names = o.names
        run = Task {
            for name in names {
                var made = Made(profile: name)
                do {
                    try await link(name, choice, into: &made, round: me)
                } catch is CancellationError {
                    break
                } catch {
                    made.problem = explain(error, name)
                }
                guard me == round else { break }
                out?.links.append(made)
            }
            if me == round { out?.busy = nil }
        }
        return run
    }

    private func link(_ name: String, _ choice: ShareChoice, into made: inout Made, round me: Int) async throws {
        let count = (out?.links.count ?? 0) + 1, total = out?.names.count ?? 1
        let which = total > 1 ? " (\(count) of \(total))" : ""
        out?.busy = "Packing \(name)\(which)..."
        let went = try hub.proxies.load(name)
        let session = try session(through: name) // first: a profile whose proxy is lost sends nothing
        defer { session.finishTasksAndInvalidate() }
        let shared = try await hub.pack(name, choice)
        try Task.checkCancellation()
        let key = newShareKey()
        let sealed = try shared.seal(key: key)
        guard sealed.count <= SharedProfile.maxBytes else {
            throw ShareProblem("It is too big to share by link (\(sealed.count / 1_000_000) MB). Share it without history, or clear some sites first.")
        }
        var request = URLRequest(url: api)
        request.httpMethod = "POST"
        request.setValue("\(choice.hours)", forHTTPHeaderField: "X-Wisp-Hours")
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        request.httpBody = sealed
        out?.busy = "Uploading \(name)\(which)..."
        let answer = try await send(request, on: session) { [weak self] in
            guard let self, me == self.round else { return }
            self.out?.busy = "Waiting: the server takes 5 links a minute (\(count - 1) of \(total) ready)"
        }
        let reply = try JSONSerialization.jsonObject(with: answer) as? [String: Any]
        guard let id = reply?["id"] as? String else { throw ShareProblem("The server's answer made no sense.") }
        let token = reply?["revoke"] as? String ?? ""
        guard me == round else { // the sheet was closed meanwhile: nobody has this link
            await cancel(id, token, through: name, went: went)
            throw CancellationError()
        }
        revoke.append((name, id, token, went))
        made.link = shareLink(id: id, key: key)
        var parts: [String] = []
        if choice.logins { parts.append("\(plural(shared.cookies.count, "cookie")) from \(plural(shared.sites().count, "site"))") }
        if choice.history { parts.append("\(plural(shared.history.count, "page")) of history") }
        if shared.proxy.kind != .none { parts.append("the proxy and its login") }
        made.summary = parts.joined(separator: ", ")
    }

    /// No more links after this; those already made stay.
    func stop() { run?.cancel() }

    func close() {
        run?.cancel()
        run = nil
        round += 1
        revoke = []
        out = nil
    }

    /// Take the links on screen off the server.
    @discardableResult
    func cancelLinks() -> Task<Void, Never>? {
        guard let o = out, o.busy == nil, !revoke.isEmpty else { return nil }
        out?.busy = "Cancelling..."
        let me = round, all = revoke
        return Task {
            var left: [(profile: String, id: String, token: String, went: ProxySpec)] = []
            for one in all {
                let problem = await cancel(one.id, one.token, through: one.profile, went: one.went)
                guard me == round else { return }
                if let i = out?.links.firstIndex(where: { $0.profile == one.profile }) {
                    if problem == nil { out?.links[i].link = nil }
                    out?.links[i].problem = problem.map { "Could not cancel it: \($0)" }
                }
                if problem != nil { left.append(one) }
            }
            revoke = left
            out?.busy = nil
            out?.cancelled = left.isEmpty
        }
    }

    /// Returns why not.
    @discardableResult
    private func cancel(_ id: String, _ token: String, through name: String, went: ProxySpec) async -> String? {
        do {
            let session = try session(through: name, else: went)
            defer { session.finishTasksAndInvalidate() }
            var request = URLRequest(url: api.appendingPathComponent(id))
            request.httpMethod = "DELETE"
            request.setValue(token, forHTTPHeaderField: "X-Wisp-Revoke")
            // Not the run's task: a link that nobody has must go even when the run was stopped.
            let answer = Task { try await send(request, on: session) }
            _ = try await answer.value
            return nil
        } catch {
            return explain(error, name)
        }
    }

    // MARK: the server

    /// A session that goes the way profile `name` goes: through its proxy, or not at all. `went` is used when the
    /// profile has none now or is gone (renamed or deleted), so that is no reason to go direct.
    private func session(through name: String?, else went: ProxySpec = ProxySpec()) throws -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 60
        config.httpAdditionalHeaders = ["User-Agent": "wisp"]
        var spec = went
        if let name, hub.profiles.exists(name) {
            let now = try hub.proxies.load(name)
            if now.kind != .none { spec = now }
        }
        if spec.kind != .none {
            guard let proxy = proxyConfiguration(spec) else { throw ShareProblem("its proxy cannot be used.") }
            config.proxyConfigurations = [proxy]
        }
        return URLSession(configuration: config)
    }

    /// The answer's body. "Too many" is waited out, for as long as two and a half of the server's minutes.
    private func send(_ request: URLRequest, on session: URLSession, waiting: () -> Void = {}) async throws -> Data {
        for attempt in 0... {
            let (data, response) = try await session.data(for: request)
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            if (200..<300).contains(status) { return data }
            if status == 429 && attempt < 10 {
                waiting()
                try await Task.sleep(for: pause)
                continue
            }
            let said = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? String
            throw ShareProblem(said ?? "The server answered \(status).")
        }
        throw ShareProblem("The server did not answer.")
    }

    private func explain(_ error: Error, _ name: String?) -> String {
        if (error as? URLError)?.code == .cancelled { return "Stopped." }
        let through = name.flatMap { hub.proxies.isProxied($0) && !(error is ProxyProblem) ? "Through \($0)'s proxy: " : nil } ?? ""
        return through + error.localizedDescription
    }

    // MARK: taking them in

    /// Share links were pasted or tapped, in profile `from` if there is one. Nothing is fetched yet: opening a
    /// link uses it up, so the user is asked first.
    func offer(_ text: String, from: String?) -> Bool {
        let links = parseLinks(text)
        guard !links.isEmpty else { return false }
        // Its proxy as it is now, for when the profile is gone or renamed by the time the link is opened. One that
        // cannot be read leads nowhere, not direct.
        let went = from.map { (try? hub.proxies.load($0)) ?? ProxySpec(kind: .http, host: "127.0.0.1", port: 9) } ?? ProxySpec()
        let store = from.flatMap(hub.profiles.existingStoreID)
        let found = links.map { Waiting(link: $0, via: from, store: store, went: went) }
        // A page can send itself to a share link at any time. A link is used up by opening it, so the one on screen
        // may hold the only copy there is: whatever comes now waits its turn.
        if incoming != nil {
            waitingLinks += found.filter { new in !waitingLinks.contains { $0.link.id == new.link.id } }
            incoming?.total = waitingLinks.count
            return true
        }
        taking += 1
        waitingLinks = found
        incoming = In(number: 1, total: found.count)
        return true
    }

    private func ask(_ claim: Claim, _ action: String) async throws -> Data {
        let network = try session(through: nil, else: claim.route)
        defer { network.finishTasksAndInvalidate() }
        var request = URLRequest(url: api.appendingPathComponent(claim.link.id).appendingPathComponent(action))
        request.httpMethod = "POST"
        request.setValue(claim.token, forHTTPHeaderField: "X-Wisp-Claim")
        return try await send(request, on: network)
    }

    private func dropClaim() {
        if let claim, incoming?.added == nil { Task { _ = try? await ask(claim, "release") } }
        claim = nil
    }

    /// The preview takes the link for this app while the receiver decides whether to add the profile.
    @discardableResult
    func fetch() -> Task<Void, Never>? {
        guard let i = incoming, !i.busy, i.got == nil, waitingLinks.indices.contains(i.number - 1) else { return nil }
        let waiting = waitingLinks[i.number - 1], me = taking
        let via = hub.profiles.names().first { waiting.store != nil && hub.profiles.existingStoreID($0) == waiting.store } ?? waiting.via
        incoming?.busy = true
        incoming?.problem = nil
        return Task {
            var reserved: Claim?
            do {
                let route = try via.flatMap { hub.profiles.exists($0) ? try hub.proxies.load($0) : nil }
                let token = tokens[waiting.link.id] ?? UUID().uuidString.replacingOccurrences(of: "-", with: "")
                tokens[waiting.link.id] = token
                let held = Claim(link: waiting.link, route: route.flatMap { $0.kind == .none ? nil : $0 } ?? waiting.went, token: token)
                reserved = held
                let got = try SharedProfile.open(try await ask(held, "reserve"), key: held.link.key)
                guard me == taking, incoming?.number == i.number else {
                    _ = try? await ask(held, "release")
                    return
                }
                claim = held
                incoming?.busy = false
                incoming?.got = got
            } catch {
                if let reserved { _ = try? await ask(reserved, "release") }
                guard me == taking, incoming?.number == i.number else { return }
                incoming?.busy = false
                incoming?.problem = explain(error, via)
            }
        }
    }

    @discardableResult
    func accept() -> Task<Void, Never>? {
        guard let i = incoming, !i.busy, let got = i.got, let claim else { return nil }
        incoming?.busy = true
        let me = taking
        return Task {
            do {
                let name: String
                if let added = i.added { name = added } else { name = try await hub.adopt(got) }
                guard me == taking, incoming?.number == i.number else { return }
                incoming?.added = name
                let reply = try await ask(claim, "finish")
                guard (try? JSONSerialization.jsonObject(with: reply) as? [String: Bool])?["taken"] == true else {
                    throw ShareProblem("The server did not confirm the link was used.")
                }
                if me == taking && incoming?.number == i.number {
                    self.claim = nil
                    hub.say(got.locked && got.proxy.kind == .none
                        ? "Added \(name). It loads nothing until you set a proxy for it, or choose None."
                        : "Added \(name).")
                    incoming?.busy = false
                    skip()
                }
            } catch {
                guard me == taking else { return }
                incoming?.busy = false
                incoming?.problem = incoming?.added == nil
                    ? "Could not add it: \(error.localizedDescription)"
                    : "The profile is here. Could not confirm the link was used: \(error.localizedDescription)"
            }
        }
    }

    /// Drop every link still waiting.
    func dismiss() {
        taking += 1
        dropClaim()
        incoming = nil
        waitingLinks = []
    }

    /// Leave this one and go on to the next link, if there is one.
    func skip() {
        guard let i = incoming, !i.busy else { return }
        dropClaim()
        if i.number < i.total { incoming = In(number: i.number + 1, total: i.total) } else { dismiss() }
    }
}

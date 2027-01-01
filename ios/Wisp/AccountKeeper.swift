import UIKit

/// Off the main thread, for what takes long with a big record.
private func aside<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
    try await Task.detached(priority: .userInitiated, operation: work).value
}

/// Who is logged in, and the backup of this phone's profiles into the account.
///
/// **Profiles stay on the phone until they are backed up**: at the Back Up button, when wisp goes to the background with
/// something changed, and at login and logout. Nothing runs on a timer. Whether another device logged in is asked once each
/// time wisp is opened or comes back to the front.
///
/// **What may remove a profile from this phone is only this:** the user (delete, or log out), a record that the server lists as
/// gone, and `GET /state` answering 200 with exactly "replaced". Everything else that a request can come to is an
/// `AccountFault`, is thrown, and changes nothing. Files are written in such an order that wisp can be stopped between any two.
@MainActor
final class AccountKeeper: ObservableObject {
    enum Phase: Equatable {
        /// Nobody is logged in: the first screen.
        case start
        /// The account is made, and the user has not said yet that the recovery code is saved.
        case code(String)
        /// Logged in; the profiles are not here yet.
        case joining
        /// wisp just started: the server is asked for a moment whether this is still the device, before pages open and change.
        case checking
        /// The only phase in which a page may open.
        case open
        /// Another device took over; what only this phone has is being sent.
        case moving
        case moved
        case leaving
    }

    @Published private(set) var phase = Phase.start { didSet { hub.hushed = phase != .open } }
    @Published private(set) var note: AccountNote
    /// The device that took over, while this one is finishing.
    @Published private(set) var other: OtherDevice?
    /// "Getting your profiles: 3 of 40"
    @Published private(set) var progress: String?
    @Published private(set) var syncing = false
    /// Why the last backup did not get through.
    @Published private(set) var problem: String?
    @Published private(set) var unsynced: [Unsynced] = []
    /// The server does not know this session any more. Everything stays and works.
    @Published private(set) var needsLogin = false

    let api: AccountAPI
    let hub: Hub
    private let vault: AccountVault
    /// What other devices call this one.
    let device: String
    private var secrets: AccountSecrets?
    private var vaultClosed = false

    /// Profiles that changed since they were last read, and how often each did.
    private var touched: Set<String>
    private var touches: [String: Int] = [:]
    private var failures = 0
    /// The server has said, since this was cleared, that it still has this account and this device.
    private var heard = false
    /// A PUT was answered 409 in this round.
    private var conflicts = false
    /// Records the server would not hand over: they are asked for again.
    private var missing = false
    /// What is owed: a backup after a login, or a look when wisp comes to the front.
    private var due: Depth?
    private var tail: Task<Void, Never>?
    private var current: Task<Void, Never>?
    private var loop: Task<Void, Never>?
    private var watching: [NSObjectProtocol] = []

    /// Tests stop wisp here, between two steps, by throwing.
    var fuse: (String) throws -> Void = { _ in }

    init(hub: Hub, api: AccountAPI = AccountAPI(), vault: AccountVault = AccountVault(), device: String = UIDevice.current.name) {
        self.hub = hub
        self.api = api
        self.vault = vault
        let name = String(String.UnicodeScalarView(device.unicodeScalars.filter { $0.properties.generalCategory != .control }.prefix(60)))
        self.device = name.isEmpty ? "iPhone" : name
        hub.clearHalves()
        note = hub.profiles.note() ?? AccountNote()
        touched = Set(hub.profiles.names().filter { hub.profiles.flag($0, Profiles.used) || hub.profiles.flag($0, Profiles.awake) })
        readVault()
        phase = place()
        hub.hushed = phase != .open
        hub.account = self
        // Deleted by the user, and wisp was stopped before it was gone.
        for id in note.deleted.keys { if let name = hub.profiles.named(id) { hub.remove(name) } }
    }

    deinit { loop?.cancel(); watching.forEach(NotificationCenter.default.removeObserver) }

    /// Begin to look and back up by itself. Until then, and in the unit tests, nothing is asked.
    func start() {
        guard watching.isEmpty else { return }
        let on = { [weak self] (name: Notification.Name, work: @escaping @MainActor (AccountKeeper) -> Void) in
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { if let self { work(self) } }
            }
        }
        watching = [on(UIApplication.didEnterBackgroundNotification) { $0.finishInBackground() },
                    on(UIApplication.willEnterForegroundNotification) { $0.due = $0.due ?? .look; $0.run() }]
        if phase == .leaving { Task { await inTurn { try? self.leave() } } }
        if phase == .open, me != nil {
            phase = .checking
            Task { await sync(.look); opened() }
            Task { try? await Task.sleep(for: .seconds(3)); opened() } // no answer is no reason to keep anyone out
        }
        run()
    }

    private func opened() {
        guard phase == .checking else { return }
        phase = .open
        run()
    }

    private func readVault() {
        do {
            let s = try vault.load()
            // The Keychain keeps what a deleted app left. That is not a login of this one.
            secrets = s?.install == note.install && !note.install.isEmpty ? s : nil
            vaultClosed = false
        } catch { vaultClosed = true }
    }

    private func place() -> Phase {
        if note.leaving { return .leaving }
        if note.moved != nil { return .moved }
        if vaultClosed && note.ready { return .open } // it is there, and will be read later
        guard let s = secrets, s.session != nil else { return .start }
        if let code = s.recovery { return .code(RecoveryCode.text(code)) }
        return note.ready ? .open : .joining
    }

    private var me: AccountAPI.Me? { secrets.flatMap { s in s.session.map { AccountAPI.Me(user: s.user, session: $0) } } }
    var user: String { note.user }
    private var profiles: Profiles { hub.profiles }

    /// What a record on this phone holds. Nil when no key here opens it.
    func open(_ file: RecordFile) async -> ProfileRecord? {
        let keys = secrets?.keys ?? []
        return try? await aside { try ProfileRecord(json: try Self.plain(file, keys)) }
    }

    nonisolated private static func plain(_ file: RecordFile, _ keys: [Data]) throws -> Data {
        for key in keys { if let plain = try? file.open(key) { return plain } }
        throw AccountTrouble("No key here opens that.")
    }

    private func save(_ change: (inout AccountNote) -> Void) throws {
        var new = note
        change(&new)
        guard new != note else { return }
        try profiles.saveNote(new)
        note = new
    }

    // MARK: - What changes here

    func touch(_ name: String) {
        objectWillChange.send()
        touches[name, default: 0] += 1
        if touched.insert(name).inserted || !profiles.flag(name, Profiles.used) { profiles.setFlag(name, Profiles.used, true) }
    }

    /// It is as the account has it.
    func untouch(_ name: String) {
        touched.remove(name)
        profiles.setFlag(name, Profiles.used, false)
        profiles.setFlag(name, Profiles.awake, false)
    }

    func touchBookmarks() { try? save { $0.marks = true } }

    func renamed(_ old: String, _ new: String) {
        touches[new] = touches.removeValue(forKey: old)
        touched.remove(old)
        touch(new)
    }

    /// Before the folder goes: its record's id is in there. One on its way may have arrived.
    func deleting(_ name: String) {
        touched.remove(name)
        guard let id = profiles.accountID(name) else { return }
        let version = max(profiles.version(name), profiles.version(name, sending: true))
        if version > 0 { try? save { $0.deleted[id] = version } }
    }

    /// A page can change its logins without a word, so one that was open at the last backup is read again at the next.
    func slept(_ name: String) {
        if phase == .open, profiles.flag(name, Profiles.awake) { touched.insert(name) }
        objectWillChange.send()
    }

    // MARK: - When

    /// One thing at a time, in the order asked for. A task that is cancelled while it waits still gets its turn.
    @discardableResult
    private func inTurn<T>(_ work: @escaping @MainActor () async -> T) async -> T {
        let before = tail
        let turn = Task { @MainActor in
            await before?.value
            return await work()
        }
        let done = Task { _ = await withTaskCancellationHandler { await turn.value } onCancel: { turn.cancel() } }
        tail = done
        current = done
        return await turn.value
    }

    private func run() {
        guard !watching.isEmpty else { return }
        loop?.cancel()
        loop = Task { [weak self] in
            while let wait = self?.pause() {
                do { try await Task.sleep(for: .seconds(wait)) } catch { return }
                await self?.tick()
            }
        }
    }

    /// Seconds until the next request, nil when there is nothing to ask.
    private func pause() -> Double? {
        switch phase {
        case .joining: return failures == 0 ? 2 : min(30, pauseAfter(failures, beat: 3))
        case .moving: return pauseAfter(max(failures, 1), beat: 5)
        case .open: return due == nil ? nil : failures == 0 ? 0 : pauseAfter(failures, beat: 5)
        case .start, .code, .checking, .moved, .leaving: return nil
        }
    }

    private func tick() async {
        if vaultClosed {
            readVault()
            if !vaultClosed { phase = place() }
        }
        if needsLogin { due = nil; return }
        let depth = due ?? .look
        due = nil
        await sync(depth)
        if failures > 0 { due = due ?? depth } // that one is still owed
    }

    /// Anything the account may not have: what the background is for.
    private var changed: Bool { !unbacked.isEmpty || !touched.isEmpty || !hub.live.isEmpty || missing || note.synced == nil }

    /// What is only on this device, by name.
    var unbacked: [String] {
        guard me != nil else { return [] }
        let names = profiles.names().filter { name in
            profiles.version(name) == 0 || profiles.flag(name, Profiles.used) || profiles.flag(name, Profiles.big)
                || (hub.live[name] == nil && profiles.flag(name, Profiles.awake))
        }
        let deleted = note.deleted.count
        return names + (note.marks ? ["bookmarks"] : []) + (deleted == 0 ? [] : ["\(deleted) deleted \(deleted == 1 ? "profile" : "profiles")"])
    }

    func finishInBackground() {
        guard phase == .open, me != nil, !needsLogin, changed else { return }
        var id = UIBackgroundTaskIdentifier.invalid
        let work = Task {
            await sync(.full)
            UIApplication.shared.endBackgroundTask(id)
        }
        id = UIApplication.shared.beginBackgroundTask(withName: "wisp account") { [weak self] in // iOS wants it to end now
            MainActor.assumeIsolated { self?.current?.cancel() }
            work.cancel()
            UIApplication.shared.endBackgroundTask(id)
        }
    }

    enum Depth {
        /// Only whether another device took over.
        case look
        /// The backup: everything that was used, and the open profiles.
        case full
    }

    /// True when the account has everything that was here when it was read, and everything it has is here.
    @discardableResult
    func sync(_ depth: Depth) async -> Bool { await inTurn { await self.round(depth) } }

    private func round(_ depth: Depth) async -> Bool {
        guard me != nil, [.open, .checking, .joining, .moving].contains(phase) else { return false }
        syncing = depth != .look
        defer { syncing = false; progress = nil }
        do {
            conflicts = false
            do { try await once(depth) } catch AccountFault.notActive { try await once(depth) } // it changed meanwhile
            if conflicts, phase == .open { // the server has another version than this phone thought: fetching it settles that
                conflicts = false
                try await once(.full)
            }
            failures = 0
            problem = nil
            return phase == .open && unsynced.isEmpty && !note.marks && note.deleted.isEmpty
        } catch {
            failed(error)
            return false
        }
    }

    private func failed(_ error: Error) {
        failures += 1
        problem = error.localizedDescription
        if error as? AccountFault == .loginAgain, !needsLogin {
            needsLogin = true
            hub.say("wisp could not back up to your account. Log in again in Settings.")
        }
    }

    // MARK: - One look or backup

    private func once(_ depth: Depth) async throws {
        guard let me else { return }
        let standing = try await api.state(me)
        needsLogin = false
        heard = true
        try fuse("asked the state")
        if note.sorting, let data = secrets?.data { try await sort(data) }
        switch standing.state {
        case .active:
            other = nil
            if phase == .joining || depth != .look { try await exchange(depth) }
        case .replaced:
            try await moveOut(standing.other)
        }
    }

    private func exchange(_ depth: Depth) async throws {
        guard let me, let data = secrets?.data else { throw AccountFault.loginAgain }
        let listed = try await api.records(me)
        let remote = Dictionary(listed.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        guard remote.count == listed.count else { throw AccountFault.unreadable }
        try fuse("listed the records")
        // Deleted ones are listed too. One that is not was never in this account: it is new to it.
        for name in profiles.names() where profiles.version(name) > 0 && remote[profiles.accountID(name) ?? ""] == nil {
            try profiles.setAccountID(name, RecordFile.newID())
            try profiles.dropRecord(name, sending: true)
            touch(name)
            try fuse("gave one a new id")
        }
        var found: [Unsynced] = []
        try await pull(me, data, listed, &found)
        if !note.ready || phase == .joining {
            try save { $0.ready = true }
            phase = .open // the account's profiles are here; what is here goes there meanwhile
        }
        try await push(me, data, remote, depth, &found)
        unsynced = found
        try save { $0.synced = Date() }
    }

    private struct Fetched: Sendable {
        let file: RecordFile
        let profile: ProfileRecord?
        let common: CommonRecord?
    }

    private func pull(_ me: AccountAPI.Me, _ data: Data, _ listed: [RemoteRecord], _ found: inout [Unsynced]) async throws {
        let here = Dictionary(profiles.names().compactMap { n in profiles.accountID(n).map { ($0, n) } }, uniquingKeysWith: { a, _ in a })
        var fetch: [RemoteRecord] = []
        for r in listed {
            if r.id == RecordFile.common {
                if !r.gone, r.version > profiles.version(nil) { fetch.append(r) }
                continue
            }
            let name = here[r.id]
            switch whatToPull(r, here: name.map { profiles.version($0) }, deleted: note.deleted[r.id]) {
            case .nothing: break
            case .older: found.append(Unsynced(name: name ?? "A profile", why: "The account has an older copy than this iPhone, so nothing was changed."))
            case .fetch: fetch.append(r)
            case .remove:
                // As it is by now: the ones before it took time, and names may have changed meanwhile.
                guard let now = profiles.named(r.id) else { break }
                // Signed in here since the last backup: it stays, and is new to the account again.
                if try await setApart(now, theirs: nil) { continue }
                if let now = profiles.named(r.id) { hub.remove(now) }
                try fuse("removed a deleted one")
            }
        }
        missing = false
        guard !fetch.isEmpty else { return }
        let api = api
        var refused: [String] = []
        try await withThrowingTaskGroup(of: (String, Fetched?).self) { group in
            func next(_ r: RemoteRecord) {
                group.addTask {
                    let file: RecordFile
                    // Gone a moment ago, or not to be had now: the others still come.
                    do { file = try await api.get(me, r.id) } catch AccountFault.gone { return ("", nil) } catch AccountFault.refused { return (r.id, nil) }
                    guard file.version >= r.version else { return (r.id, Fetched(file: file, profile: nil, common: nil)) }
                    let plain = try? file.open(data)
                    let common = r.id == RecordFile.common
                    return (r.id, Fetched(file: file, profile: common ? nil : plain.flatMap { try? ProfileRecord(json: $0) },
                                          common: common ? plain.flatMap { try? CommonRecord(json: $0) } : nil))
                }
            }
            var rest = fetch[...], done = 0
            for _ in 0..<6 { if let r = rest.popFirst() { next(r) } }
            while let (id, got) = try await group.next() {
                done += 1
                progress = "Getting your profiles: \(done) of \(fetch.count)"
                if let got { try await receive(got, &found) } else if !id.isEmpty { refused.append(id) }
                if let r = rest.popFirst() { next(r) }
            }
        }
        missing = !refused.isEmpty
        if missing { // one line, however many: their names are inside what did not come
            let name = refused.count > 1 ? "\(refused.count) profiles" : profiles.named(refused[0]) ?? (refused[0] == RecordFile.common ? "Bookmarks" : "A profile")
            found.append(Unsynced(name: name, why: "wisp could not get this from the account. It tries again."))
        }
    }

    private func receive(_ got: Fetched, _ found: inout [Unsynced]) async throws {
        if let common = got.common { return try receive(common, got.file) }
        let id = got.file.id
        guard let record = got.profile else {
            found.append(Unsynced(name: profiles.named(id) ?? (id == RecordFile.common ? "Bookmarks" : "A profile"), why: "This wisp could not read it. Nothing was changed."))
            return
        }
        var lock = false
        var given: ProxySpec? // the proxy that was given here, to go on with when this profile is replaced
        if let name = profiles.named(id) {
            // Sent from here, and the answer got lost: it is what this phone had then, and it may have changed since.
            if profiles.record(name, sending: true) == got.file {
                try fuse("found a lost answer")
                return try profiles.sent(name)
            }
            if profiles.version(name) == 0 || profiles.flag(name, Profiles.used) {
                let base = await base(of: name)
                let now = try await hub.now(name, known: base?.profile)
                if try await aside({ try (base?.with(now) ?? ProfileRecord(new: now)).mark == record.mark }) {
                    try profiles.saveRecord(name, got.file)
                    if !profiles.flag(name, Profiles.waiting) { untouch(name) }
                    return
                }
                // A proxy given here since the last backup is not taken off by a copy without one.
                lock = hub.proxies.isProxied(name) && base?.profile.locked != true && !record.profile.locked
                if lock { given = hub.proxy(of: name) }
            }
            // The one that keeps the name must not go out without the proxy that this phone gave it.
            if try await setApart(name, theirs: record.profile) {
                lock = hub.proxies.isProxied(name) && !record.profile.locked
                given = nil // the one set apart has it
            }
        }
        try fuse("before putting one in place")
        let placed = try hub.takeIn(record, got.file, lock: lock, keeping: given, step: fuse)
        if lock { touch(placed) }
        if note.deleted[id] != nil { try save { $0.deleted[id] = nil } }
        try fuse("put one in place")
    }

    /// Before the account's copy takes its place, or it goes because it was deleted elsewhere: has this one signed in
    /// somewhere since its last backup? Then it becomes a profile of its own, and true.
    private func setApart(_ name: String, theirs: SharedProfile?) async throws -> Bool {
        // Version 0 was never backed up, but maybe for an answer that got lost: then what was on its way is what to compare with.
        let unanswered = profiles.version(name) == 0
        guard !profiles.flag(name, Profiles.waiting),
              unanswered || profiles.flag(name, Profiles.used) || profiles.flag(name, Profiles.awake) || hub.live[name] != nil else { return false }
        guard let id = profiles.accountID(name) else { return false }
        let read = try await reading(id, name) { name -> (base: ProfileRecord?, now: ProfileNow) in
            var base = await self.base(of: name)
            if unanswered, let sent = self.profiles.record(name, sending: true) { base = await self.open(sent) }
            try self.fuse("reading")
            return (base, try await self.hub.now(name, known: base?.profile))
        }
        guard let read else { return false } // deleted meanwhile: nothing to set apart
        let (name, base, now) = (read.name, read.got.base, read.got.now)
        let mine = signedIn(try (base?.with(now) ?? ProfileRecord(new: now)).profile)
        if let base, mine == signedIn(base.profile) { return false }
        if let theirs, mine == signedIn(theirs) { return false }
        try profiles.setAccountID(name, RecordFile.newID()) // never backed up under this one
        try profiles.dropRecord(name, sending: true)
        touch(name)
        try fuse("set one apart")
        return true
    }

    private struct SignedIn: Equatable {
        var cookies: [WebCookie]
        var storage: [String: [String: String]]
    }

    private func signedIn(_ p: SharedProfile) -> SignedIn {
        SignedIn(cookies: p.cookies.sorted { [$0.domain, $0.path, $0.name].joined(separator: "\n") < [$1.domain, $1.path, $1.name].joined(separator: "\n") }, storage: p.storage.filter { !$0.value.isEmpty })
    }

    /// The bookmarks: the server's, with what was added or removed here since the last backup.
    private func receive(_ got: CommonRecord, _ file: RecordFile) throws {
        if profiles.record(nil, sending: true) == file { return try profiles.sent(nil) }
        let mine = profiles.bookmarks() // not `hub.state`, which stands still while the account's screens are up
        let first = profiles.version(nil) == 0
        let last = first ? nil : profiles.record(nil).flatMap { f in (try? Self.plain(f, secrets?.keys ?? [])).flatMap { try? CommonRecord(json: $0) } }
        let base = last?.bookmarks ?? []
        var merged = got.bookmarks
        if first || note.marks {
            let removed = Set(base.map(\.url)).subtracting(mine.map(\.url))
            merged.removeAll { removed.contains($0.url) }
            merged += mine.filter { m in !base.contains { $0.url == m.url } && !got.bookmarks.contains { $0.url == m.url } }
        }
        // Start page and search engine: the account's, unless one was changed here since the last backup. A phone that is
        // joining keeps what it has where the account says nothing.
        let myHome = profiles.startPage(), myGoogle = profiles.setting("google") != nil
        let home = first ? got.home ?? myHome : note.marks && myHome != last?.home ? myHome : got.home
        let google = first || !(note.marks && myGoogle != (last?.search == "google")) ? got.search.map { $0 == "google" } ?? myGoogle : myGoogle
        let ahead = merged != got.bookmarks || home != got.home || google != (got.search == "google")
        if ahead { try save { $0.marks = true } }
        hub.setShared(merged, home: home, google: google)
        try profiles.saveRecord(nil, file)
        if !ahead { try save { $0.marks = false } }
    }

    private func base(of name: String?) async -> ProfileRecord? {
        guard let file = profiles.record(name) else { return nil }
        return await open(file)
    }

    private func push(_ me: AccountAPI.Me, _ data: Data, _ remote: [String: RemoteRecord], _ depth: Depth, _ found: inout [Unsynced]) async throws {
        for (id, version) in note.deleted {
            if let r = remote[id], !r.gone, r.version <= version { try await api.delete(me, id, version: r.version + 1) }
            try fuse("deleted one there")
            try save { $0.deleted[id] = nil }
        }
        if let trouble = try await sendCommon(me, data, remote[RecordFile.common]) { found.append(trouble) }
        let order = Dictionary(hub.state.recent.enumerated().map { ($1, $0) }, uniquingKeysWith: { a, _ in a })
        let names = profiles.names().sorted { (order[$0] ?? .max, $0) < (order[$1] ?? .max, $1) }.filter { name in
            (profiles.version(name) == 0 && !profiles.flag(name, Profiles.big)) || touched.contains(name) || (depth == .full && hub.live[name] != nil)
        }
        for (n, name) in names.enumerated() {
            if names.count > 3 { progress = "Sending your profiles: \(n + 1) of \(names.count)" }
            guard profiles.exists(name) else { continue }
            if let trouble = try await send(name, me, data, profiles.accountID(name).flatMap { remote[$0] }) { found.append(trouble) }
        }
        for name in profiles.names() where profiles.flag(name, Profiles.big) && !found.contains(where: { $0.name == name }) { found.append(tooBig(name)) }
    }

    private func tooBig(_ name: String) -> Unsynced { Unsynced(name: name, why: "It is too big to back up (6 MB at most). Clear some sites in it.") }

    /// The profile with this id now: it may have been renamed or deleted while something was awaited.
    private func find(_ id: String, _ likely: String) -> String? { profiles.accountID(likely) == id ? likely : profiles.named(id) }

    /// Read the profile with this id under the name it has. It may be renamed while it is read, and another may take its
    /// old name: then it is read again. Nil once it is deleted.
    private func reading<T>(_ id: String, _ likely: String, _ work: (String) async throws -> T) async throws -> (name: String, got: T)? {
        var likely = likely
        while let name = find(id, likely) {
            do {
                let got = try await work(name)
                if find(id, name) == name { return (name, got) }
            } catch {
                if find(id, name) == name { throw error }
            }
            likely = name
        }
        return nil
    }

    private static let lostPassword = "Its proxy password cannot be read on this iPhone. Set its proxy again."

    /// Send one profile if its content is not what the server has. Returns why it cannot be sent, when trying again is no help.
    private func send(_ name: String, _ me: AccountAPI.Me, _ data: Data, _ remote: RemoteRecord?) async throws -> Unsynced? {
        let id = try profiles.needAccountID(name)
        try fuse("gave it an id")
        var here = profiles.version(name)
        guard var next = versionToSend(here: here, remote) else { return nil } // told in pull
        let count = touches[name, default: 0]
        touched.remove(name)
        do {
            let resent = try await sendAgain(name, id, next, me)
            if resent { (here, next) = (next, next + 1) }
            let read = try await reading(id, name) { name -> (base: ProfileRecord?, now: ProfileNow)? in
                let held = self.profiles.record(name)
                var base: ProfileRecord?
                if let held { base = await self.open(held) }
                if held != nil, base == nil {
                    if self.profiles.flag(name, Profiles.waiting) { return nil }
                    if let remote, remote.version == here { base = await self.open(try await self.api.get(me, id)) }
                }
                try self.fuse("reading")
                return (base, try await self.hub.now(name, known: base?.profile))
            }
            guard let read else { return nil } // deleted meanwhile
            guard let (base, now) = read.got else { return Unsynced(name: read.name, why: "Its logins are locked with the key of another account.") }
            // Sent now, the account would not have the proxy that was given here, and it would be called saved.
            if !hub.proxies.kept(read.name, by: base?.profile.proxy) {
                touched.insert(read.name)
                profiles.setFlag(read.name, Profiles.used, true)
                return Unsynced(name: read.name, why: Self.lostPassword)
            }
            if now.profile.cookies.count > cookiesMax, let there = find(id, name) {
                touched.insert(there)
                profiles.setFlag(there, Profiles.used, true)
                return Unsynced(name: there, why: "It has more than 5,000 cookies, the most an account takes. Clear some sites in it.")
            }
            let had = base, same = here > 0 && (remote != nil || resent), version = next
            let file: RecordFile? = try await aside {
                let record = try had?.with(now) ?? ProfileRecord(new: now)
                if same, let had, record.mark == had.mark { return nil }
                return try RecordFile(id: id, version: version, plain: record.json(), data: data)
            }
            guard let file else {
                if let there = find(id, name) { profiles.setFlag(there, Profiles.big, false) } // what the account has fits
                settled(find(id, name), count)
                return nil
            }
            guard let there = find(id, name) else { return nil } // deleted meanwhile
            profiles.setFlag(there, Profiles.used, true) // until the server says it has this content
            guard file.sealed.count <= RecordFile.maxBytes else { throw AccountFault.big("") }
            try profiles.saveRecord(there, file, sending: true)
            try fuse("before sending")
            try await api.put(me, file)
            try fuse("sent, and not noted yet")
            guard let there = find(id, name) else { return nil }
            try profiles.sent(there)
            try fuse("noted what was sent")
            profiles.setFlag(there, Profiles.big, false)
            settled(there, count)
            return nil
        } catch AccountFault.big {
            guard let there = find(id, name) else { return nil }
            profiles.setFlag(there, Profiles.big, true)
            try? profiles.dropRecord(there, sending: true)
            return tooBig(there)
        } catch AccountFault.full(let words) {
            if let there = find(id, name) { touched.insert(there); try? profiles.dropRecord(there, sending: true) } // refused: not on its way
            return Unsynced(name: name, why: words)
        } catch AccountFault.conflict {
            // Not sent, whatever the server has. The next round fetches that and settles it.
            conflicts = true
            guard let there = find(id, name) else { return nil }
            touched.insert(there)
            return Unsynced(name: there, why: "Another version was saved first.")
        } catch AccountFault.notActive(.replaced) where phase == .moving {
            // The server has some version of it, maybe one whose answer got lost, but nobody can say that it is this content.
            return find(id, name).map { Unsynced(name: $0, why: Self.late) }
        } catch {
            if let there = find(id, name) { touched.insert(there) }
            throw error
        }
    }

    /// A request that was given up on can still arrive. So a version has one content until the server has answered for it:
    /// what was on its way goes again, as it was, before anything newer. True when the server took it.
    private func sendAgain(_ name: String?, _ id: String, _ version: Int, _ me: AccountAPI.Me) async throws -> Bool {
        guard let pending = profiles.record(name, sending: true), pending.id == id, pending.version == version else { return false }
        // A replaced device may only add. "No" for the one it was sending means that it arrived: nobody else writes its id.
        // Every device writes the id of the bookmarks, so of them it says nothing.
        do { try await api.put(me, pending) } catch AccountFault.notActive(.replaced) where phase == .moving && id != RecordFile.common {}
        try fuse("sent again")
        try profiles.sent(name.map { find(id, $0) ?? $0 })
        return true
    }

    /// The server has it as it was read. One that is awake, or changed meanwhile, may be different already.
    private func settled(_ name: String?, _ count: Int) {
        guard let name else { return }
        if touches[name, default: 0] != count {
            touched.insert(name)
            return
        }
        profiles.setFlag(name, Profiles.used, false)
        profiles.setFlag(name, Profiles.awake, hub.live[name] != nil)
    }

    private static let late = "It has changes that the other device does not have."

    /// Returns why the bookmarks cannot be sent, when the profiles can still go.
    private func sendCommon(_ me: AccountAPI.Me, _ data: Data, _ remote: RemoteRecord?) async throws -> Unsynced? {
        var here = profiles.version(nil), listed = remote
        // The server has lost the record or gone back on it. Sent as version 1, it would forget what this phone has seen,
        // and any older copy would count as newer.
        if (remote?.version ?? 0) < here {
            try save { $0.marks = true } // so logging out asks first
            return Unsynced(name: "Bookmarks", why: "The account no longer has the copy this iPhone last saw, so nothing was changed.")
        }
        let pages = profiles.bookmarks(), home = profiles.startPage(), google = profiles.setting("google") != nil
        guard note.marks || (remote == nil && !(pages.isEmpty && home == nil && !google && here == 0)), var version = versionToSend(here: here, remote) else { return nil }
        do {
            if try await sendAgain(nil, RecordFile.common, version, me) {
                listed = RemoteRecord(id: RecordFile.common, version: version)
                (here, version) = (version, version + 1)
            }
            let base = profiles.record(nil).flatMap { f in (try? Self.plain(f, secrets?.keys ?? [])).flatMap { try? CommonRecord(json: $0) } }
            let record = (base ?? CommonRecord()).with(pages, home: home, google: google)
            if listed == nil || base == nil || record.mark != base?.mark {
                let file = try RecordFile(id: RecordFile.common, version: version, plain: record.json(), data: data)
                try profiles.saveRecord(nil, file, sending: true)
                try await api.put(me, file)
                try fuse("sent the bookmarks")
                try profiles.sent(nil)
            }
        } catch AccountFault.conflict {
            conflicts = true
            return nil
        } catch AccountFault.big(let words), AccountFault.full(let words) {
            try? profiles.dropRecord(nil, sending: true)
            return Unsynced(name: "Bookmarks", why: words)
        }
        if profiles.bookmarks() == pages, profiles.startPage() == home, (profiles.setting("google") != nil) == google { try save { $0.marks = false } }
        return nil
    }

    // MARK: - Another device took over

    /// The server said, with status 200, that this device is replaced. What it never had is sent first, and only what it has
    /// goes from here. Other changes keep their last backup for comparison when the same account returns.
    private func moveOut(_ who: OtherDevice?) async throws {
        guard let me, let data = secrets?.data else { return }
        phase = .moving
        other = who
        var kept: [Unsynced] = []
        var keepIDs: Set<String> = []
        // Before the pages close: a cookie that lasts as long as its page is still there. A page may change with nothing to say
        // so, and nothing was asked of the server since: whatever was open since the last backup is compared.
        for name in profiles.names() where profiles.version(name) > 0 && !profiles.flag(name, Profiles.big)
            && (profiles.flag(name, Profiles.used) || profiles.flag(name, Profiles.awake) || hub.live[name] != nil) {
            let base = await base(of: name), now = try await hub.now(name, known: base?.profile)
            if let base, hub.proxies.kept(name, by: base.profile.proxy), try await aside({ base.with(now).mark == base.mark }) {
                untouch(name)
            } else {
                kept.append(Unsynced(name: name, why: Self.late))
                if hub.proxies.isProxied(name), base?.profile.locked == false { keepIDs.insert(name) }
            }
        }
        let new = profiles.names().filter { profiles.version($0) == 0 }
        for (n, name) in new.enumerated() {
            progress = "Sending your profiles: \(n + 1) of \(new.count)"
            if let trouble = try await send(name, me, data, nil) { kept.append(trouble) }
        }
        hub.closeAll()
        // The bookmarks: sent when the account has none. Changes it does not have stay here and join the next login.
        do { if profiles.version(nil) == 0 { _ = try await sendCommon(me, data, nil) } } catch AccountFault.notActive(.replaced) {}
        let unsentMarks = note.marks || (profiles.version(nil) == 0 && hasShared)
        for name in profiles.names() where profiles.flag(name, Profiles.big) && !kept.contains(where: { $0.name == name }) { kept.append(tooBig(name)) }
        try fuse("before removing")
        let staying = Set(kept.map(\.name))
        for name in profiles.names() where !staying.contains(name)
            && mayGo(version: profiles.version(name), unsent: profiles.flag(name, Profiles.used), tooBig: profiles.flag(name, Profiles.big)) {
            hub.remove(name)
            try fuse("removed one")
        }
        unsynced = kept
        for name in keepIDs where profiles.exists(name) { touch(name) }
        try forgetSession(bookmarksToo: !unsentMarks, keepIDs: keepIDs) {
            $0 = AccountNote(user: $0.user, moved: who ?? OtherDevice(device: "another device"), kept: kept, marks: unsentMarks)
        }
        phase = .moved
    }

    /// There is something here that belongs to no profile.
    private var hasShared: Bool { !profiles.bookmarks().isEmpty || profiles.startPage() != nil || profiles.setting("google") != nil }

    /// End the session. Kept records retain their versions until the next login can compare account keys.
    private func forgetSession(bookmarksToo: Bool = true, keepIDs: Set<String> = [], _ change: (inout AccountNote) -> Void) throws {
        let stay = profiles.names()
        for name in stay where !keepIDs.contains(name) { try profiles.forgetAccount(name) }
        if bookmarksToo {
            hub.setShared([], home: nil, google: false)
            try profiles.dropRecord(nil)
        }
        try profiles.dropRecord(nil, sending: true)
        touched = []
        try fuse("before forgetting the session")
        try save(change) // from here on what is in the Keychain logs nobody in
        try fuse("forgot the session")
        // A record that stays may be the only one that knows some of a profile, so its key stays with it.
        if (stay.map(Optional.some) + [nil]).contains(where: { profiles.record($0) != nil }), var s = secrets {
            s.old = s.keys
            s.data = nil
            s.session = nil
            s.recovery = nil
            try vault.save(s)
        } else { try vault.clear() }
        secrets = nil
        needsLogin = false
        problem = nil
        other = nil
        failures = 0
    }

    // MARK: - Logging in

    /// A new account that is being asked for, on its own in the Keychain: if the answer is lost, or wisp is stopped before it
    /// noted the login, the account can be there already, and its recovery code is nowhere else.
    private var asked: AccountVault { AccountVault(service: vault.service + ".new") }

    static let passwordMin = 10
    static let userRules = "A username has 3 to 32 letters a to z, digits, dots, - or _, and starts with a letter or a digit."

    /// Why these cannot be a new account's, or nil.
    static func refuse(user: String, password: String, again: String) -> String? {
        if !AccountKeys.validUser(AccountKeys.user(user)) { return userRules }
        return refuse(password: password, again: again)
    }

    static func refuse(password: String, again: String) -> String? {
        if password.count < passwordMin { return "The password needs \(passwordMin) characters or more." }
        return password == again ? nil : "The two passwords are not the same."
    }

    /// Each of these returns why not, or nil.
    func makeAccount(_ typed: String, _ password: String) async -> String? {
        let user = AccountKeys.user(typed)
        if let no = Self.refuse(user: user, password: password, again: password) { return no }
        return await attempting {
            let keys = await LoginKeys.from(user: user, password: password)
            let before = try self.asked.load()
            let again = before?.user == user && before?.data != nil && before?.recovery != nil
            let data = again ? before!.data! : AccountKeys.random(32), recovery = again ? before!.recovery! : AccountKeys.random(20)
            if !again { try self.asked.save(AccountSecrets(install: "", user: user, data: data, recovery: recovery)) }
            let session: String
            do {
                session = try await self.api.new(user: user, keys: keys, recovery: LoginKeys(recovery: recovery), data: data, device: self.device)
            } catch let fault as AccountFault where !again && fault != .offline && fault != .unreadable {
                try? self.asked.clear() // it said no: there is no such account of ours
                throw fault
            } catch AccountFault.taken(let words) where again {
                guard let l = try? await self.api.login(user: user, keys: keys, device: self.device),
                      (try? AccountKeys.open(keys.wrap, l.wrapped, AccountKeys.dataKey)) == data else { throw AccountFault.taken(words) }
                session = l.session
            }
            try self.fuse("made the account")
            try await self.begin(user, session, data, new: true)
        }
    }

    func logIn(_ typed: String, _ password: String) async -> String? {
        let user = AccountKeys.user(typed)
        guard AccountKeys.validUser(user), !password.isEmpty else { return "The username or password is not right." }
        return await attempting {
            let keys = await LoginKeys.from(user: user, password: password)
            let l = try await self.api.login(user: user, keys: keys, device: self.device)
            guard let data = try? AccountKeys.open(keys.wrap, l.wrapped, AccountKeys.dataKey), data.count == 32 else { throw AccountFault.unreadable }
            try await self.begin(user, l.session, data)
        }
    }

    /// Forgotten password: the recovery code opens the account, and gives it a new password.
    func recover(_ typed: String, code: String, _ password: String) async -> String? {
        let user = AccountKeys.user(typed)
        guard AccountKeys.validUser(user) else { return Self.userRules }
        guard let bytes = RecoveryCode.read(code) else { return "A recovery code has 32 letters and digits. Check that all of it is there." }
        if let no = Self.refuse(password: password, again: password) { return no }
        return await attempting {
            let recovery = LoginKeys(recovery: bytes)
            let wrapped = try await self.api.openRecovery(user: user, recovery: recovery)
            guard let data = try? AccountKeys.open(recovery.wrap, wrapped, AccountKeys.dataKey), data.count == 32 else { throw AccountFault.unreadable }
            let keys = await LoginKeys.from(user: user, password: password)
            let l = try await self.api.recover(user: user, recovery: recovery, keys: keys, data: data, device: self.device)
            try await self.begin(user, l.session, data)
        }
    }

    private func attempting(_ work: @escaping @MainActor () async throws -> Void) async -> String? {
        await inTurn {
            do { try await work(); return nil } catch { return error.localizedDescription }
        }
    }

    private func begin(_ user: String, _ session: String, _ data: Data, new isNew: Bool = false) async throws {
        // Without a note this is a fresh install, and what the Keychain has is of one that was deleted. With one, a Keychain that
        // does not answer stops this: it may have the only key to logins that wait here.
        let before = profiles.note() == nil ? nil : try vault.load()
        let old = (before?.keys ?? []).filter { $0 != data }
        // The same key is the same account, whose code the user may never have seen.
        let recovery = [try asked.load(), before].compactMap { $0 }.first { $0.data == data }?.recovery
        let new = AccountSecrets(install: RecordFile.newID(), user: user, session: session, data: data, old: old, recovery: recovery)
        try vault.save(new)
        try fuse("saved the login")
        // The server has nothing of a new account, so nothing is waited for. Profiles deleted from another account are not this one's.
        let deleted = before?.data == data ? note.deleted : [:]
        try save { $0 = AccountNote(install: new.install, user: user, ready: isNew, sorting: true, deleted: deleted, marks: $0.marks) }
        try fuse("logged in")
        try? asked.clear() // the login has all of it now
        hub.closeAll()
        secrets = new
        needsLogin = false
        problem = nil
        failures = 0
        unsynced = []
        due = .full
        try await sort(data)
        touched.formUnion(profiles.names().filter { profiles.flag($0, Profiles.used) })
        phase = place()
        run()
    }

    /// An id and a version belong to one data key, not to a username: an account can be deleted and its name taken again. A
    /// profile whose record this key does not open is new to this account: a new id, and never sent. What only an older key
    /// opens is sealed again with this one. Can be run again after a stop, and nothing is synced before it is done.
    private func sort(_ data: Data) async throws {
        guard let s = secrets else { return }
        for name in profiles.names() {
            if let file = profiles.record(name) {
                if await opens(file, data), file.id == profiles.accountID(name) { continue }
                let keys = s.keys
                if let plain = try? await aside({ try Self.plain(file, keys) }) {
                    let id = RecordFile.newID()
                    // First the record, then its id: until both are there it counts as never sent.
                    try profiles.saveRecord(name, try await aside { try RecordFile(id: id, version: 0, plain: plain, data: data) })
                    try fuse("sealed a record again")
                    try profiles.setAccountID(name, id)
                } else {
                    // One that waits is not dropped: `send` names it, and it cannot be opened until its key is back.
                    if !profiles.flag(name, Profiles.waiting) { try profiles.dropRecord(name) } // WebKit has its logins
                    try profiles.setAccountID(name, RecordFile.newID())
                }
            } else if let file = profiles.record(name, sending: true), await opens(file, data) { continue
            } else if profiles.accountID(name) != nil { try profiles.setAccountID(name, RecordFile.newID()) }
            try profiles.dropRecord(name, sending: true)
            touch(name)
            try fuse("moved a profile over")
        }
        if let file = profiles.record(nil), await !opens(file, data) {
            let keys = s.keys
            if let new = try? await aside({ try RecordFile(id: file.id, version: 0, plain: Self.plain(file, keys), data: data) }) { try profiles.saveRecord(nil, new) } else { try profiles.dropRecord(nil) }
            try profiles.dropRecord(nil, sending: true)
        }
        // Nothing here needs an older key now, but for a record that none opened, and it has not helped that one.
        if !s.old.isEmpty {
            secrets?.old = []
            try vault.save(secrets!)
        }
        try save { $0.sorting = false }
    }

    private func opens(_ file: RecordFile, _ data: Data) async -> Bool { (try? await aside { try file.open(data) }) != nil }

    /// The user ticked "I saved it".
    func codeSaved() {
        guard case .code = phase, var s = secrets else { return }
        s.recovery = nil
        do { try vault.save(s) } catch { return problem = error.localizedDescription }
        secrets = s
        phase = place()
        run()
    }

    /// Back from "Getting your profiles" to the first screen. Profiles that were here before stay; those of the account go again.
    func cancelJoining() async {
        current?.cancel() // a download that hangs is not waited for
        await inTurn {
            guard self.phase == .joining, let me = self.me else { return }
            try? await self.api.release(me)
            for name in self.profiles.names() where self.profiles.version(name) > 0 && self.profiles.flag(name, Profiles.waiting) && !self.touched.contains(name) {
                self.hub.remove(name)
            }
            let keepIDs = Set(self.profiles.names().filter { self.profiles.flag($0, Profiles.used) && self.hub.proxies.isProxied($0) })
            try? self.forgetSession(bookmarksToo: false, keepIDs: keepIDs) { $0 = AccountNote(marks: $0.marks) }
            self.phase = .start
        }
    }

    // MARK: - Settings

    enum LogOut: Equatable {
        case done
        /// These have changes that the account does not have.
        case unsaved([String], why: String)
    }

    /// The last backup did not get through, so what `logOut` names may or may not be in the account.
    var unsure: Bool { needsLogin || !heard }

    func logOut(anyway: Bool = false) async -> LogOut {
        await inTurn {
            guard self.phase == .open else { return .done }
            if !anyway {
                self.touched.formUnion(self.profiles.names().filter { self.profiles.flag($0, Profiles.used) })
                self.heard = false
                var sent = await self.round(.full)
                // What changed while it was sending goes too.
                if sent, !self.unsaved(known: true).isEmpty { sent = await self.round(.full) }
                guard self.phase == .open else { return .done } // another device took over
                let left = self.unsaved(known: sent)
                if !left.isEmpty { return .unsaved(left, why: self.problem ?? self.unsynced.first?.why ?? "") }
            }
            do {
                try self.save { $0.leaving = true }
                try self.fuse("leaving")
                self.phase = .leaving // no page is used while the server takes its time
                if let me = self.me { try? await self.api.release(me) }
                try self.leave()
                return .done
            } catch { return .unsaved([], why: error.localizedDescription) }
        }
    }

    /// What the account does not have, by name. `known`: the last sync got through, so only what changed since it was read.
    /// Otherwise everything that the account may not have, awake pages too.
    private func unsaved(known: Bool) -> [String] {
        // The server does not know this phone any more, or did not say: the account may be deleted, so nothing may be
        // anywhere but here.
        if needsLogin || !heard { return profiles.names() + (note.marks || hasShared ? ["bookmarks"] : []) }
        let flags = known ? [Profiles.used, Profiles.big] : [Profiles.used, Profiles.awake, Profiles.big]
        let names = profiles.names().filter { name in profiles.version(name) == 0 || flags.contains { profiles.flag(name, $0) } || (!known && hub.live[name] != nil) }
        let deleted = note.deleted.count
        return names + (note.marks ? ["bookmarks"] : []) + (deleted == 0 ? [] : ["\(deleted) deleted \(deleted == 1 ? "profile" : "profiles")"])
    }

    /// The user said it may all go. Also at the next start, when wisp was stopped half way.
    private func leave() throws {
        phase = .leaving
        for name in profiles.names() {
            hub.remove(name)
            try fuse("removed one")
        }
        try forgetSession { $0 = AccountNote() }
        unsynced = []
        phase = .start
    }

    func changePassword(_ old: String, _ new: String) async -> String? {
        if let no = Self.refuse(password: new, again: new) { return no }
        return await attempting {
            guard let me = self.me, let data = self.secrets?.data else { throw AccountFault.loginAgain }
            async let a = LoginKeys.from(user: me.user, password: old)
            async let b = LoginKeys.from(user: me.user, password: new)
            try await self.api.password(me, old: a, new: b, data: data)
        }
    }

    /// The account is erased from the server. The profiles stay here, and wisp asks for an account for them again.
    func deleteAccount(_ password: String) async -> String? {
        await attempting {
            guard let me = self.me else { throw AccountFault.loginAgain }
            try await self.api.erase(me, keys: await LoginKeys.from(user: me.user, password: password))
            self.hub.closeAll()
            try self.forgetSession(bookmarksToo: false) { $0 = AccountNote() }
            self.unsynced = []
            self.phase = .start
        }
    }

    /// For "Log In Again": the first screen, with everything where it is.
    func askAgain() {
        guard phase == .open, needsLogin else { return }
        hub.closeAll()
        phase = .start
    }

    /// Changed their mind: wisp goes on without syncing.
    func notNow() { if phase == .start, needsLogin { phase = place() } }
}

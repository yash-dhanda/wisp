import UIKit

/// Off the main thread, for what takes long with a big record.
private func aside<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
    try await Task.detached(priority: .userInitiated, operation: work).value
}

/// Keeps the profiles of this phone the same as the account's: who is logged in, when to sync, and the sync.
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
        /// Logged in; the profiles are not here yet, or the other device is still sending.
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
    /// The device this one waits for.
    @Published private(set) var other: OtherDevice?
    /// "Getting your profiles: 3 of 40"
    @Published private(set) var progress: String?
    @Published private(set) var syncing = false
    /// Why the last sync did not get through.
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
    /// A PUT was answered 409 in this round.
    private var conflicts = false
    /// Records the server would not hand over: they are asked for again.
    private var missing = false
    private var lastSync = Date.distantPast
    private var soon: Date?
    private var tail: Task<Void, Never>?
    private var current: Task<Void, Never>?
    private var loop: Task<Void, Never>?
    private var watching: [NSObjectProtocol] = []

    // Tests turn these.
    var beat = 30.0, every = 180.0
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

    /// Begin to sync by itself. Until then, and in the unit tests, nothing is asked.
    func start() {
        guard watching.isEmpty else { return }
        let on = { [weak self] (name: Notification.Name, work: @escaping @MainActor (AccountKeeper) -> Void) in
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { if let self { work(self) } }
            }
        }
        watching = [on(UIApplication.didEnterBackgroundNotification) { $0.finishInBackground() },
                    on(UIApplication.willEnterForegroundNotification) { $0.soon = Date(); $0.run() }]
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
        soonAgain()
    }

    /// A page can change its logins without a word, so one that was awake at the last sync is read when it goes to sleep.
    func slept(_ name: String) {
        if phase == .open, profiles.flag(name, Profiles.awake) { touched.insert(name) }
        if touched.contains(name) { soonAgain() }
    }

    private func soonAgain() {
        guard phase == .open, loop != nil else { return }
        soon = Date() + 2
        run()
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

    /// Seconds until the next look, nil when there is nothing to ask.
    private func pause() -> Double? {
        switch phase {
        case .joining: return failures == 0 ? 2 : min(30, pauseAfter(failures, beat: 3))
        case .moving: return pauseAfter(max(failures, 1), beat: 5)
        case .open: return max(0, min(pauseAfter(failures, beat: beat), soon?.timeIntervalSinceNow ?? .infinity))
        case .start, .code, .checking, .moved, .leaving: return nil
        }
    }

    private func tick() async {
        if vaultClosed {
            readVault()
            if !vaultClosed { phase = place() }
        }
        if needsLogin { soon = nil; return }
        // The page on screen may have changed without saying so: it is read, but that is not a change yet.
        if let shown = hub.state.active, UIApplication.shared.applicationState == .active { touched.insert(shown) }
        let changed = !touched.isEmpty || note.marks || !note.deleted.isEmpty || missing || note.synced == nil
        let due = soon != nil || failures > 0 || Date().timeIntervalSince(lastSync) >= every
        soon = nil
        // A replaced device sends what was new on it whenever it gets through, so the list is read now and then anyway.
        let stale = Date().timeIntervalSince(lastSync) >= every
        await sync(changed && due || stale ? .quiet : .look)
    }

    func finishInBackground() {
        guard phase == .open, me != nil, !needsLogin else { return }
        try? save { $0.unheard = true } // until this sync is through: wisp may be killed during it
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
        /// Only whether another device wants to take over.
        case look
        /// What was used since the last time.
        case quiet
        /// Awake profiles too.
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
                try await once(depth == .look ? .quiet : depth)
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
        try? save { $0.unheard = true }
        if error as? AccountFault == .loginAgain, !needsLogin {
            needsLogin = true
            hub.say("wisp could not sync your account. Log in again in Settings.")
        }
    }

    // MARK: - One sync

    private func once(_ depth: Depth) async throws {
        guard let me else { return }
        let standing = try await api.state(me)
        needsLogin = false
        try fuse("asked the state")
        if note.sorting, let data = secrets?.data { try await sort(data) }
        switch standing.state {
        case .waiting:
            guard phase == .joining else { throw AccountFault.notActive(.waiting) }
            other = standing.other
        case .active:
            other = nil
            if phase == .joining || depth != .look { try await exchange(depth) }
        case .handover: // at once, and all of it: the other device waits 40 seconds
            try await exchange(.full)
            var after = try await api.state(me)
            // It may have stopped waiting. A release from a replaced device forgets its session, and then this iPhone would
            // be told "Log in again" and go on with profiles that the other one has.
            if after.state == .handover {
                try await api.release(me)
                try fuse("released")
                after = try await api.state(me)
            }
            if after.state == .replaced { try await moveOut(after.other) }
        case .replaced:
            try await moveOut(standing.other)
        }
    }

    private func exchange(_ depth: Depth) async throws {
        guard let me, let data = secrets?.data else { throw AccountFault.loginAgain }
        let began = Date()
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
        lastSync = Date()
        try save {
            $0.synced = Date()
            if depth == .full { $0.unheard = false }
        }
        if Date().timeIntervalSince(began) > 10 { soon = Date() } // another device may have come meanwhile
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
                hub.remove(name!)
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
            }
        }
        try fuse("before putting one in place")
        try hub.takeIn(record, got.file, step: fuse)
        if note.deleted[id] != nil { try save { $0.deleted[id] = nil } }
        try fuse("put one in place")
    }

    /// The bookmarks: the server's, and at the first time also those that were only here.
    private func receive(_ got: CommonRecord, _ file: RecordFile) throws {
        if profiles.record(nil, sending: true) == file { return try profiles.sent(nil) }
        let mine = profiles.bookmarks() // not `hub.state`, which stands still while the account's screens are up
        let extra = profiles.version(nil) == 0 ? mine.filter { m in !got.bookmarks.contains { $0.url == m.url } } : []
        if !extra.isEmpty { try save { $0.marks = true } }
        hub.setBookmarks(got.bookmarks + extra)
        try profiles.saveRecord(nil, file)
        if extra.isEmpty { try save { $0.marks = false } }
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

    private func tooBig(_ name: String) -> Unsynced { Unsynced(name: name, why: "It is too big to sync (6 MB at most). Clear some sites in it.") }

    /// The profile with this id now: it may have been renamed or deleted while something was awaited.
    private func find(_ id: String, _ likely: String) -> String? { profiles.accountID(likely) == id ? likely : profiles.named(id) }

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
            guard let name = find(id, name) else { return nil }
            let held = profiles.record(name)
            var base: ProfileRecord?
            if let held { base = await open(held) }
            if held != nil, base == nil {
                if profiles.flag(name, Profiles.waiting) { return Unsynced(name: name, why: "Its logins are locked with the key of another account.") }
                if let remote, remote.version == here { base = await open(try await api.get(me, id)) }
            }
            let now = try await hub.now(name, known: base?.profile)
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
        guard phase != .moving, let pending = profiles.record(name, sending: true), pending.id == id, pending.version == version else { return false }
        try await api.put(me, pending)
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
        let pages = profiles.bookmarks()
        guard note.marks || (remote == nil && !(pages.isEmpty && here == 0)), var version = versionToSend(here: here, remote) else { return nil }
        do {
            if try await sendAgain(nil, RecordFile.common, version, me) {
                listed = RemoteRecord(id: RecordFile.common, version: version)
                (here, version) = (version, version + 1)
            }
            let base = profiles.record(nil).flatMap { f in (try? Self.plain(f, secrets?.keys ?? [])).flatMap { try? CommonRecord(json: $0) } }
            let record = (base ?? CommonRecord()).with(pages)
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
        if profiles.bookmarks() == pages { try save { $0.marks = false } }
        return nil
    }

    // MARK: - Another device took over

    /// The server said, with status 200, that this device is replaced. What it never had is sent first, and only what it has
    /// goes from here. Anything else stays, is named, and joins the next login as a profile of its own.
    private func moveOut(_ who: OtherDevice?) async throws {
        guard let me, let data = secrets?.data else { return }
        phase = .moving
        other = who
        var kept: [Unsynced] = []
        // Before the pages close: a cookie that lasts as long as its page is still there. While syncs were not getting through,
        // an awake page may have changed with nothing to say so, and is compared too.
        let doubtful = note.unheard ? [Profiles.used, Profiles.awake] : [Profiles.used]
        for name in profiles.names() where profiles.version(name) > 0 && !profiles.flag(name, Profiles.big)
            && (doubtful.contains { profiles.flag(name, $0) } || (note.unheard && hub.live[name] != nil)) {
            let base = await base(of: name), now = try await hub.now(name, known: base?.profile)
            if let base, try await aside({ base.with(now).mark == base.mark }) { untouch(name) } else { kept.append(Unsynced(name: name, why: Self.late)) }
        }
        let new = profiles.names().filter { profiles.version($0) == 0 }
        for (n, name) in new.enumerated() {
            progress = "Sending your profiles: \(n + 1) of \(new.count)"
            if let trouble = try await send(name, me, data, nil) { kept.append(trouble) }
        }
        hub.closeAll()
        let marks = profiles.bookmarks()
        // The bookmarks: sent when the account has none. Changes it does not have stay here and join the next login.
        do { if profiles.version(nil) == 0 { _ = try await sendCommon(me, data, nil) } } catch AccountFault.notActive(.replaced) {}
        let unsentMarks = !marks.isEmpty && (note.marks || profiles.version(nil) == 0)
        for name in profiles.names() where profiles.flag(name, Profiles.big) && !kept.contains(where: { $0.name == name }) { kept.append(tooBig(name)) }
        try fuse("before removing")
        let staying = Set(kept.map(\.name))
        for name in profiles.names() where !staying.contains(name)
            && mayGo(version: profiles.version(name), unsent: profiles.flag(name, Profiles.used), tooBig: profiles.flag(name, Profiles.big)) {
            hub.remove(name)
            try fuse("removed one")
        }
        unsynced = kept
        // Bookmarks that the account does not have stay on the disk all along, wherever wisp is stopped.
        if unsentMarks { try profiles.dropRecord(nil) }
        try forgetSession(bookmarksToo: !unsentMarks) { $0 = AccountNote(user: $0.user, moved: who ?? OtherDevice(device: "another device"), kept: kept) }
        phase = .moved
    }

    /// No session any more. The profiles that stay belong to no account: a new one gets them as new ones.
    private func forgetSession(bookmarksToo: Bool = true, _ change: (inout AccountNote) -> Void) throws {
        let stay = profiles.names()
        for name in stay { try profiles.forgetAccount(name) }
        if bookmarksToo {
            hub.setBookmarks([])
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
            self.other = l.standing.state == .waiting ? l.standing.other : nil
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
            self.other = nil // the recovery code never waits for another device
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
        lastSync = .distantPast
        soon = Date()
        try await sort(data)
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

    /// Not waiting for the other device: what it has not sent stays behind.
    func dontWait() async {
        await inTurn {
            guard let me = self.me else { return }
            do { _ = try await self.api.now(me) } catch { self.failed(error) }
        }
        await sync(.quiet)
    }

    /// Back from "Getting the latest" to the first screen. Profiles that were here before stay; those of the account go again.
    func cancelJoining() async {
        current?.cancel() // a download that hangs is not waited for
        await inTurn {
            guard self.phase == .joining, let me = self.me else { return }
            try? await self.api.release(me)
            for name in self.profiles.names() where self.profiles.version(name) > 0 && self.profiles.flag(name, Profiles.waiting) && !self.touched.contains(name) {
                self.hub.remove(name)
            }
            try? self.profiles.dropRecord(nil)
            try? self.forgetSession(bookmarksToo: false) { $0 = AccountNote() } // the bookmarks here stay
            self.phase = .start
        }
    }

    // MARK: - Settings

    enum LogOut: Equatable {
        case done
        /// These have changes that the account does not have.
        case unsaved([String], why: String)
    }

    func logOut(anyway: Bool = false) async -> LogOut {
        await inTurn {
            guard self.phase == .open else { return .done }
            if !anyway {
                self.touched.formUnion(self.profiles.names().filter { self.profiles.flag($0, Profiles.used) })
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
                if let me = self.me { try? await self.api.release(me) }
                try self.leave()
                return .done
            } catch { return .unsaved([], why: error.localizedDescription) }
        }
    }

    /// What the account does not have, by name. `known`: the last sync got through, so only what changed since it was read.
    /// Otherwise everything that the account may not have, awake pages too.
    private func unsaved(known: Bool) -> [String] {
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

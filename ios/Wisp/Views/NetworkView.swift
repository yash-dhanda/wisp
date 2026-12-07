import SwiftUI

/// Where the network form opens from: a new profile (the name typed so far, maybe empty) or an existing one.
enum NetworkTarget: Identifiable {
    case create(String)
    case edit(String)

    var id: String {
        switch self {
        case .create: "create"
        case .edit(let n): "edit-\(n)"
        }
    }
}

/// What the form holds, as typed.
private struct NetworkFields: Equatable {
    var kind: ProxyKind = .none
    var host = ""
    var port = ""
    var user = ""
    var pass = ""

    init() {}
    init(_ p: ProxySettings) {
        kind = p.kind
        host = p.host
        port = p.isOn ? String(p.port) : ""
        user = p.user
        pass = p.pass
    }

    func settings() throws -> ProxySettings {
        try ProxySettings.check(kind: kind, host: host, port: port, user: user, pass: pass)
    }
}

/// New profile (name and network) or an existing profile's network. The same fields as the desktop dialog.
struct NetworkSheet: View {
    @EnvironmentObject var hub: Hub
    @Environment(\.dismiss) private var dismiss
    let target: NetworkTarget
    /// A profile was made with these settings; the caller opens it.
    let onCreated: (String) -> Void

    @State private var name = ""
    @State private var f = NetworkFields()
    @State private var loaded = false
    @State private var failure: String?
    @State private var result: ProxyTestResult?
    @State private var testing: Task<Void, Never>?

    private var creating: Bool { if case .create = target { true } else { false } }
    private var cleanName: String { name.trimmingCharacters(in: .whitespaces) }
    private var nameProblem: String? {
        if cleanName.isEmpty { return nil }
        if !validName(cleanName) { return "Names use letters, digits, - and _ only, up to 64 characters." }
        if hub.state.all.contains(cleanName) { return "A profile named \(cleanName) already exists." }
        return nil
    }
    private var canSave: Bool { !creating || (validName(cleanName) && nameProblem == nil) }

    var body: some View {
        NavigationStack {
            Form {
                if creating {
                    Section {
                        LabeledContent("Name") {
                            TextField("work", text: $name)
                                .multilineTextAlignment(.trailing)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                        }
                    } footer: {
                        if let nameProblem { Text(nameProblem) }
                    }
                }
                Section {
                    Picker("Proxy", selection: $f.kind) {
                        ForEach(ProxyKind.allCases, id: \.self) { Text($0.title).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    if f.kind != .none { fields }
                } header: {
                    Text("Network")
                } footer: {
                    Text(help)
                }
                if f.kind != .none { testSection }
                if let failure {
                    Section { Text(failure).foregroundStyle(.red) }
                }
            }
            .navigationTitle(creating ? "New profile" : "Network · \(editedName)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(creating ? "Create profile" : "Save", action: save).disabled(!canSave)
                }
            }
            .onAppear(perform: load)
            .onChange(of: f) {
                testing?.cancel()
                testing = nil
                result = nil
                failure = nil
            }
            .onDisappear { testing?.cancel() }
        }
    }

    private var editedName: String { if case .edit(let n) = target { n } else { "" } }

    @ViewBuilder
    private var fields: some View {
        LabeledContent("Host") {
            TextField("proxy.example.com", text: $f.host)
                .multilineTextAlignment(.trailing)
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
        }
        LabeledContent("Port") {
            TextField(f.kind == .http ? "8080" : "1080", text: $f.port)
                .multilineTextAlignment(.trailing)
                .keyboardType(.numberPad)
        }
        LabeledContent("Username") {
            TextField("optional", text: $f.user)
                .multilineTextAlignment(.trailing)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
        }
        LabeledContent("Password") {
            SecureField("optional", text: $f.pass)
                .multilineTextAlignment(.trailing)
        }
    }

    private var testSection: some View {
        Section {
            Button(action: runTest) {
                HStack {
                    Text("Test")
                    if testing != nil { Spacer(); ProgressView() }
                }
            }
            .disabled(testing != nil)
            if let result {
                if case .connected = result {
                    Label(result.text, systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                } else {
                    Label(result.text, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red)
                }
            }
        } footer: {
            if !creating { Text("Saving a changed proxy puts the profile to sleep and wakes it again, because a proxy only takes effect on a fresh load.") }
        }
    }

    private var help: String {
        switch f.kind {
        case .none: "Pages in this profile go straight to the internet."
        case .http: "Pages in this profile load through this HTTP proxy, which carries TCP only. A login for an HTTP proxy relies on WebKit retrying after a 407 answer and may not work: SOCKS5 is the dependable choice. The password is kept in the iPhone's Keychain, not in the profile's files."
        case .socks5: "Pages in this profile load through this SOCKS5 proxy, the dependable choice for a proxy with a login. The password is kept in the iPhone's Keychain, not in the profile's files."
        }
    }

    private func load() {
        guard !loaded else { return }
        loaded = true
        switch target {
        case .create(let typed): name = typed
        case .edit(let n):
            do { f = NetworkFields(try hub.network(n)) } catch {
                failure = "\(error.localizedDescription) Saving replaces them."
            }
        }
    }

    private func runTest() {
        failure = nil
        result = nil
        let settings: ProxySettings
        do { settings = try f.settings() } catch {
            result = .failed(error.localizedDescription)
            return
        }
        testing = Task { @MainActor in
            let r = await ProxyTest.run(settings)
            guard !Task.isCancelled else { return }
            result = r
            testing = nil
        }
    }

    private func save() {
        failure = nil
        do {
            let settings = try f.settings()
            switch target {
            case .create:
                try hub.createProfile(cleanName, network: settings)
                onCreated(cleanName)
            case .edit(let n):
                try hub.setNetwork(n, settings)
                dismiss()
            }
        } catch {
            failure = error.localizedDescription
        }
    }
}

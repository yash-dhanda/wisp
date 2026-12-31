import SwiftUI

/// What the proxy screen is for: an existing profile, or a new one about to be made.
struct ProxyTarget: Identifiable {
    let name: String
    var isNew = false
    var id: String { name }
}

struct ProxyView: View {
    private enum Pick: String, CaseIterable {
        case auto = "Auto", http = "HTTP", socks5 = "SOCKS5", none = "None"
        var kind: ProxyKind? {
            switch self {
            case .auto: return nil
            case .http: return .http
            case .socks5: return .socks5
            case .none: return ProxyKind.none
            }
        }
    }

    @EnvironmentObject var hub: Hub
    @Environment(\.dismiss) private var dismiss
    let target: ProxyTarget
    var onSaved: () -> Void = {}

    @State private var pick = Pick.auto
    @State private var host = ""
    @State private var port = ""
    @State private var user = ""
    @State private var pass = ""
    @State private var result: (ok: Bool, message: String)?
    @State private var busy = false
    @State private var hasPass = false
    @FocusState private var typingHost: Bool

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("Kind", selection: $pick) { ForEach(Pick.allCases, id: \.self) { Text($0.rawValue) } }
                        .pickerStyle(.segmented)
                } footer: {
                    Text("Pages and downloads use this profile’s proxy. iOS can still fetch a certificate’s missing issuer over your connection. WebRTC, WebTransport and Safe Browsing are off.")
                }
                if pick != .none {
                    Section {
                        TextField("Host (or paste the whole proxy)", text: $host)
                            .keyboardType(.URL)
                            .focused($typingHost)
                        TextField("Port", text: $port)
                            .keyboardType(.numberPad)
                        TextField("User name (optional)", text: $user)
                        SecureField(hasPass ? "Password saved: leave empty to keep it" : "Password (optional)", text: $pass)
                    }
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    Section {
                        Button(busy ? "Testing…" : "Test") { go(save: false) }.disabled(busy)
                    } footer: {
                        Text("Test checks the connection and looks up its exit address through the proxy.")
                    }
                }
                if let exit = hub.proxyCheck(target.name)?.exit {
                    LabeledContent("Exit address", value: exit.ip)
                }
                if let result {
                    Text(result.message).foregroundStyle(result.ok ? Color.green : Color.red)
                }
            }
            .navigationTitle("Proxy for \(target.name)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button(target.isNew ? "Create" : "Save") { go(save: true) }.disabled(busy) }
            }
        }
        .onAppear(perform: fill)
        // A whole line in the host field fills every field once the field is left (or on Test and Save), never
        // while it is still being typed: "1.2.3.4:8080" is already a whole line before ":user:password" follows.
        .onChange(of: typingHost) { _, typing in if !typing { split() } }
    }

    private func fill() {
        guard !target.isNew, let saved = hub.proxy(of: target.name), saved.kind != ProxyKind.none else { return }
        pick = saved.kind == .http ? .http : .socks5
        host = saved.host
        port = String(saved.port)
        user = saved.user
        hasPass = !saved.pass.isEmpty
    }

    /// socks5://user:pass@1.2.3.4:1080 or 1.2.3.4:8080:user:pass typed or pasted into the host field.
    private func split() {
        guard proxyHost(host) == nil, let p = parsePastedProxy(host) else { return }
        host = p.host
        port = String(p.port)
        if !p.user.isEmpty { user = p.user; pass = p.pass }
        if let k = p.kind { pick = k == .http ? .http : .socks5 }
    }

    private func go(save: Bool) {
        split()
        result = nil
        // None, or nothing typed under Auto: no proxy.
        if pick == .none || (pick == .auto && host.isEmpty && port.isEmpty) {
            if save { finish(ProxySpec()) } else { result = (false, "Type the proxy's host and port first.") }
            return
        }
        switch proxyForm(pick.kind ?? .http, host, port, user, pass) {
        case .failure(let problem):
            result = (false, problem.message)
        case .success(let typed):
            if save, pick.kind != nil { return finish(typed) }
            busy = true
            Task {
                // What is tested includes a saved password. Auto tries SOCKS5, then HTTP.
                var full = target.isNew ? typed : hub.withSavedPass(target.name, typed)
                var found: ProxyKind?
                var answer = (ok: false, message: "")
                for kind in pick.kind.map({ [$0] }) ?? [.socks5, .http] {
                    full.kind = kind
                    answer = await testProxy(full)
                    if answer.ok { found = kind; break }
                }
                if let found, !save {
                    full.kind = found
                    if let exit = await ProxyExit.lookup(full) { answer.message += ". Exit address: \(exit.ip)." }
                }
                busy = false
                if save {
                    guard let found else {
                        result = (false, "Could not tell whether this is HTTP or SOCKS5: neither worked. Pick one. \(answer.message)")
                        return
                    }
                    var spec = typed
                    spec.kind = found
                    finish(spec)
                } else {
                    if let found, pick == .auto {
                        answer.message = "Found \(found == .socks5 ? "a SOCKS5" : "an HTTP") proxy. \(answer.message)"
                    }
                    result = answer
                }
            }
        }
    }

    private func finish(_ spec: ProxySpec) {
        let problem = target.isNew ? hub.createWith(target.name, spec) : hub.setProxy(target.name, spec)
        if let problem {
            result = (false, problem)
        } else {
            dismiss()
            onSaved()
        }
    }
}

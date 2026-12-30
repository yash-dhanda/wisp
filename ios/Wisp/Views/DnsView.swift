import SwiftUI

struct DnsSection: View {
    @EnvironmentObject var hub: Hub

    var body: some View {
        Section {
            NavigationLink { DnsView(now: hub.state.dns) } label: { LabeledContent("DNS", value: dnsLabel(hub.state.dns)) }
        } footer: {
            Text("Finds the addresses of sites for profiles without a proxy.")
        }
    }
}

/// Who looks names up for profiles without a proxy. A service is tried before it is saved, so a wrong one cannot cut
/// every page off. The phone's own is saved at once: it is the way back when a service stops answering.
struct DnsView: View {
    private enum Pick: Hashable { case phone, service(String), own }

    @EnvironmentObject var hub: Hub
    @Environment(\.dismiss) private var dismiss
    @State private var pick: Pick?
    @State private var own: String
    @State private var problem: String?
    @State private var trying: Task<Void, Never>?

    init(now: String?) {
        let listed = dnsServices.contains { $0.url == now }
        _pick = State(initialValue: now.map { $0.isEmpty ? nil : listed ? .service($0) : .own } ?? .phone)
        _own = State(initialValue: listed ? "" : now ?? "")
        _problem = State(initialValue: now == "" ? "The saved setting cannot be read, so pages do not load. Choose a DNS." : nil)
    }

    var body: some View {
        ScrollViewReader { scroll in
            Form {
                Section {
                    Picker("DNS", selection: $pick) {
                        choice("The phone's own", "As set in iOS").tag(Pick?.some(.phone))
                        ForEach(dnsServices, id: \.self) { choice($0.name, $0.about).tag(Pick?.some(.service($0.url))) }
                        choice("Your own", "Any DNS over HTTPS service").tag(Pick?.some(.own))
                    }
                    .pickerStyle(.inline)
                    .labelsHidden()
                    if pick == .own {
                        TextField("dns.example.com", text: $own)
                            .keyboardType(.URL)
                            .textContentType(.URL)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .submitLabel(.done)
                            .onSubmit(save)
                            .accessibilityLabel("Address")
                            .accessibilityIdentifier("dnsAddress")
                    }
                    if let problem {
                        Text(problem).foregroundStyle(.red).id("problem").accessibilityIdentifier("dnsProblem")
                    }
                } header: {
                    Text("DNS finds the address of a site. With a service from this list it does so encrypted, so your network does not see the names of the sites you open this way.")
                        .font(.footnote)
                        .textCase(nil)
                        .padding(.bottom, 8)
                } footer: {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("If the service stops answering, pages do not load until you change this.")
                        Text("A profile with a proxy does not use this: its proxy finds the sites.")
                        Text("Video calls, and names only your own network knows, like a printer's, still use the phone's own DNS.")
                        if pick == .own { Text("The phone's own DNS also finds the service itself, when its address is a name.") }
                    }
                }
                .disabled(trying != nil)
            }
            .onChange(of: problem) { _, text in
                guard let text else { return }
                withAnimation { scroll.scrollTo("problem") }
                AccessibilityNotification.Announcement(text).post()
            }
        }
        .navigationTitle("DNS")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button(trying == nil ? "Save" : "Trying it…", action: save).disabled(trying != nil || !changed)
            }
        }
        .onChange(of: pick) { _, new in
            problem = new == .phone ? hub.setDns(nil) : nil
        }
        .onChange(of: own) { problem = nil }
        .onDisappear { trying?.cancel() } // left before it answered: nothing is saved
    }

    private func choice(_ title: String, _ about: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
            Text(about).font(.subheadline).foregroundStyle(.secondary)
        }
    }

    /// What is picked is not what is saved.
    private var changed: Bool {
        switch pick {
        case .service(let url): return url != hub.state.dns
        case .own: return !own.isEmpty && own != hub.state.dns
        case .phone: return hub.state.dns != nil // it could not be saved: Save tries again
        case nil: return false
        }
    }

    private func save() {
        guard changed, trying == nil else { return }
        if pick == .phone { return problem = hub.setDns(nil) }
        var url = own
        if case .service(let s) = pick { url = s }
        guard let clean = dnsUrl(url) else {
            problem = "Type an address like dns.example.com or https://dns.example.com/dns-query."
            return
        }
        problem = nil
        trying = Task {
            let why = await Doh(clean).check()
            if Task.isCancelled { return }
            trying = nil
            problem = why ?? hub.setDns(clean)
            if problem == nil { dismiss() }
        }
    }
}

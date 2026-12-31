import SwiftUI
import UIKit

private let sharingWarning = "Anyone who logs in to this account gets all your profiles, already signed in to your sites. Do not share it."
let whatStaysBehind = "Downloads do not come along. Sites that keep their login in IndexedDB, like WhatsApp Web, ask you to sign in again, and others may when they see another kind of device."

/// What wisp shows instead of its pages until someone is logged in.
struct AccountGate<Content: View>: View {
    @EnvironmentObject var account: AccountKeeper
    @EnvironmentObject var sharing: Sharing
    @ViewBuilder let content: () -> Content

    var body: some View {
        Group {
            switch account.phase {
            case .open: content()
            case .start: StartView()
            case .code(let code): CodeView(code: code)
            case .joining: JoiningView()
            case .moving, .moved: MovedView()
            case .checking, .leaving: ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .onChange(of: account.phase == .open) { _, open in
            if !open { sharing.close(); sharing.dismiss() } // nothing of the profiles stays on screen
        }
    }
}

private enum WayIn: Hashable { case make, logIn, recover }

/// A line of text that is a button, as tall as a finger needs. A frame around the button would not widen what can be tapped.
private struct Plain: View {
    let title: String
    init(_ title: String) { self.title = title }
    var body: some View { Text(title).frame(minWidth: 44, minHeight: 44).contentShape(Rectangle()) }
}

/// What is said, and the buttons under it, held at the bottom. With very large text they would cover much of the screen,
/// so there they follow the words.
private struct Said<Words: View, Buttons: View>: View {
    @Environment(\.dynamicTypeSize) private var size
    @ViewBuilder let words: () -> Words
    @ViewBuilder let buttons: () -> Buttons

    var body: some View {
        let large = size.isAccessibilitySize
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                words()
                if large { stacked.padding(.top, 8) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(24)
        }
        .safeAreaInset(edge: .bottom) {
            if !large { stacked.padding(.horizontal, 24).padding(.vertical, 12).background(.bar) }
        }
    }

    private var stacked: some View { VStack(spacing: 12, content: buttons).controlSize(.large) }
}

private struct WaysIn: ViewModifier {
    func body(content: Content) -> some View {
        content.navigationDestination(for: WayIn.self) { way in
            switch way {
            case .make: MakeAccountView()
            case .logIn: LogInView()
            case .recover: RecoverView()
            }
        }
    }
}

/// Nobody is logged in.
private struct StartView: View {
    @EnvironmentObject var account: AccountKeeper

    var body: some View {
        let count = account.hub.profiles.names().count
        NavigationStack {
            Said {
                Text("Welcome to wisp").font(.largeTitle.bold()).accessibilityAddTraits(.isHeader)
                if account.needsLogin {
                    Text("Log in again to go on backing up. Your profiles stay on this iPhone.")
                } else if count > 0 {
                    Text("Make an account to keep using wisp. Your \(count == 1 ? "profile moves" : "\(count) profiles move") into it, and you can log in with the same username and password on your other devices.")
                } else {
                    Text("Your profiles belong to your account. Log in on another device and they are there, signed in as you left them.")
                }
                if count > 0 {
                    Text("If you already have an account, log in: the profiles here join it.").foregroundStyle(.secondary)
                }
                Text("Everything is locked on your device first. The server cannot read it.").foregroundStyle(.secondary)
            } buttons: {
                big("Make an Account", .make).buttonStyle(.borderedProminent)
                big("Log In", .logIn).buttonStyle(.bordered)
                if account.needsLogin { Button { account.notNow() } label: { Plain("Not Now") } }
            }
            .modifier(WaysIn())
        }
    }

    private func big(_ title: String, _ way: WayIn) -> some View {
        NavigationLink(value: way) { Text(title).frame(maxWidth: .infinity) }
    }
}

/// The parts that the forms share.
private struct Warning: View {
    var body: some View {
        Section {
            Label(sharingWarning, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red)
        } footer: {
            Text("To hand over one profile, use Share.")
        }
    }
}

private struct UserField: View {
    @Binding var user: String
    var body: some View {
        TextField("Username", text: $user)
            .textContentType(.username)
            .keyboardType(.asciiCapable)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .accessibilityIdentifier("user")
    }
}

private struct NewPasswordFields: View {
    @Binding var password: String
    @Binding var again: String
    var body: some View {
        SecureField("New password", text: $password).textContentType(.newPassword).accessibilityIdentifier("newPassword")
        SecureField("New password again", text: $again).textContentType(.newPassword).accessibilityIdentifier("newPasswordAgain")
    }
}

/// Asked where one logs in or makes an account. It is the device's choice, kept at once.
private struct ScriptButtonChoice: View {
    let hub: Hub
    @ObservedObject var button: ScriptButton

    var body: some View {
        Section {
            Toggle("Have it", isOn: Binding(get: { button.have }, set: { hub.setScriptButton($0) })).tint(.blue)
        } header: {
            Text("Script Button")
        } footer: {
            Text("wisp has a script button by the page's controls. " + scriptButtonWarning)
        }
    }
}

/// The button that does it, busy while it does, and why it did not.
private struct Go: View {
    let title: String
    var role: ButtonRole?
    let busy: Bool
    let problem: String?
    let action: () -> Void

    var body: some View {
        Section {
            if let problem { Text(problem).foregroundStyle(.red).accessibilityIdentifier("problem") }
            Button(role: role, action: action) {
                HStack {
                    Text(title)
                    Spacer()
                    if busy { ProgressView() }
                }
            }
            .disabled(busy)
        }
        .onChange(of: problem) { _, text in if let text { AccessibilityNotification.Announcement(text).post() } }
    }
}

private struct MakeAccountView: View {
    @EnvironmentObject var account: AccountKeeper
    @State private var user = ""
    @State private var password = ""
    @State private var again = ""
    @State private var problem: String?
    @State private var busy = false

    var body: some View {
        Form {
            Warning()
            Section { UserField(user: $user) } footer: { Text("3 to 32 of a to z, 0 to 9, dot, dash and underscore.") }
            Section { NewPasswordFields(password: $password, again: $again) } footer: { Text("\(AccountKeeper.passwordMin) characters or more.") }
            ScriptButtonChoice(hub: account.hub, button: account.hub.scriptButton)
            Go(title: "Make the Account", busy: busy, problem: problem, action: go)
        }
        .disabled(busy)
        .navigationTitle("Make an Account")
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(busy)
        .onDisappear { password = ""; again = "" }
    }

    private func go() {
        problem = AccountKeeper.refuse(user: user, password: password, again: again)
        guard problem == nil else { return }
        busy = true
        Task {
            problem = await account.makeAccount(user, password)
            busy = false
            if problem == nil { password = ""; again = "" }
        }
    }
}

private struct LogInView: View {
    @EnvironmentObject var account: AccountKeeper
    @State private var user = ""
    @State private var password = ""
    @State private var problem: String?
    @State private var busy = false

    var body: some View {
        Form {
            Warning()
            Section {
                UserField(user: $user)
                SecureField("Password", text: $password).textContentType(.password).submitLabel(.go).onSubmit(go).accessibilityIdentifier("password")
            }
            ScriptButtonChoice(hub: account.hub, button: account.hub.scriptButton)
            Go(title: "Log In", busy: busy, problem: problem, action: go)
            Section { NavigationLink("Forgot Password?", value: WayIn.recover) } footer: { Text("Press Back Up on your other device first: this one gets what was last backed up, and the other is logged out. " + whatStaysBehind) }
        }
        .disabled(busy)
        .navigationTitle("Log In")
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(busy)
        .onAppear { if user.isEmpty { user = account.user } }
        .onDisappear { password = "" }
    }

    private func go() {
        guard !busy else { return }
        problem = nil
        busy = true
        Task {
            problem = await account.logIn(user, password)
            busy = false
            if problem == nil { password = "" }
        }
    }
}

private struct RecoverView: View {
    @EnvironmentObject var account: AccountKeeper
    @State private var user = ""
    @State private var code = ""
    @State private var password = ""
    @State private var again = ""
    @State private var problem: String?
    @State private var busy = false
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        Form {
            Section {
                UserField(user: $user)
                // With very large text "Recovery code" does not fit the empty field; VoiceOver still says it in full.
                TextField("Recovery code", text: $code, prompt: size.isAccessibilitySize ? Text("Code") : nil, axis: .vertical)
                    .font(code.isEmpty ? .body : .body.monospaced()) // the wider letters would cut the empty field's words
                    .textInputAutocapitalization(.characters)
                    .autocorrectionDisabled()
                    .accessibilityIdentifier("recoveryCode")
            } footer: {
                Text("The 32 letters and digits you saved when you made the account. Without the password or this code nobody can open it, wisp neither.")
            }
            Section { NewPasswordFields(password: $password, again: $again) } footer: { Text("\(AccountKeeper.passwordMin) characters or more. The recovery code stays the same.") }
            Section {
                Text("Your other device is logged out at once. What it has not backed up is not in your account.")
                    .accessibilityIdentifier("recoverLoses")
            }
            Go(title: "Change Password and Log In", busy: busy, problem: problem, action: go)
        }
        .disabled(busy)
        .navigationTitle("Forgot Password")
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(busy)
        .onAppear { if user.isEmpty { user = account.user } }
        .onDisappear { password = ""; again = ""; code = "" }
    }

    private func go() {
        problem = AccountKeeper.refuse(password: password, again: again)
        guard problem == nil else { return }
        busy = true
        Task {
            problem = await account.recover(user, code: code, password)
            busy = false
            if problem == nil { password = ""; again = ""; code = "" }
        }
    }
}

/// Shown once, when the account is made.
private struct CodeView: View {
    @EnvironmentObject var account: AccountKeeper
    let code: String
    @State private var saved = false
    @State private var copied = false
    @Environment(\.dynamicTypeSize) private var size

    /// So many groups to a line: left to itself it breaks them unevenly.
    private func lines(_ each: Int) -> String {
        let groups = code.split(separator: "-")
        return stride(from: 0, to: groups.count, by: each).map { groups.dropFirst($0).prefix(each).joined(separator: "-") }.joined(separator: "-\n")
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    // Four groups to a line, two with very large text, one where two are too wide.
                    ViewThatFits(in: .horizontal) {
                        groups(size.isAccessibilitySize ? 2 : 4)
                        groups(1)
                    }
                    Button(copied ? "Copied" : "Copy", action: copy)
                } footer: {
                    Text("If you forget your password, this code is the only way back to your profiles. wisp cannot send it again. Keep it where you keep important things, not only on this iPhone.")
                }
                Section { Toggle("I saved it", isOn: $saved).accessibilityIdentifier("saved") }
                Go(title: "Continue", busy: false, problem: account.problem) { account.codeSaved() }.disabled(!saved)
            }
            .navigationTitle("Your Recovery Code")
            .navigationBarTitleDisplayMode(.inline)
        }
    }

    private func groups(_ each: Int) -> some View {
        Text(lines(each))
            .font(.title3.monospaced())
            .textSelection(.enabled)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("code")
            .accessibilityLabel(code.map(String.init).joined(separator: " "))
    }

    private func copy() {
        // Not to other devices, and not for long.
        UIPasteboard.general.setItems([["public.utf8-plain-text": code]], options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(600)])
        copied = true
        AccessibilityNotification.Announcement("Copied").post()
    }
}

/// Logged in; the profiles are on their way.
private struct JoiningView: View {
    @EnvironmentObject var account: AccountKeeper
    @State private var hurried = false

    var body: some View {
        ScrollView {
            VStack(spacing: 20) {
                ProgressView().controlSize(.large).padding(.top, 60)
                Text(account.progress ?? "Getting your profiles…").font(.title3.bold()).monospacedDigit()
                if let problem = account.problem {
                    Text(problem).foregroundStyle(.red)
                    Button("Try Again") { Task { await account.sync(.look) } }.buttonStyle(.bordered).controlSize(.large)
                }
                Button { Task { await account.cancelJoining() } } label: { Plain("Cancel") }
            }
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity)
            .padding(24)
        }
    }
}

/// Another device took over.
private struct MovedView: View {
    @EnvironmentObject var account: AccountKeeper

    var body: some View {
        let device = account.note.moved?.device ?? account.other?.device ?? "another device"
        NavigationStack {
            Said {
                Text("You logged in on \(device), so your profiles moved there.").font(.title2.bold()).accessibilityAddTraits(.isHeader)
                if account.phase == .moving {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text(account.progress ?? "Finishing here…").monospacedDigit()
                    }
                    if let problem = account.problem { Text(problem).foregroundStyle(.red) }
                } else {
                    Text("Log in to bring them back here. That logs \(device) out.").foregroundStyle(.secondary)
                }
                if !account.note.kept.isEmpty {
                    Text("Still on this iPhone, because the account does not have \(account.note.kept.count == 1 ? "it" : "them"):").bold()
                    UnsyncedList(list: account.note.kept)
                    Text(account.note.kept.count == 1 ? "It joins your account when you log in here." : "They join your account when you log in here.").foregroundStyle(.secondary)
                }
            } buttons: {
                Group {
                    NavigationLink(value: WayIn.logIn) { Text("Log In").frame(maxWidth: .infinity) }.buttonStyle(.borderedProminent)
                    NavigationLink(value: WayIn.make) { Plain("Make Another Account") }
                }
                .disabled(account.phase == .moving)
            }
            .modifier(WaysIn())
        }
    }
}

struct UnsyncedList: View {
    let list: [Unsynced]
    var body: some View {
        ForEach(Array(list.enumerated()), id: \.offset) { _, one in
            VStack(alignment: .leading, spacing: 2) {
                Text(one.name)
                Text(one.why).font(.footnote).foregroundStyle(.secondary)
            }
        }
    }
}

// MARK: - In Settings

struct AccountSection: View {
    @EnvironmentObject var account: AccountKeeper

    var body: some View {
        Section {
            LabeledContent("Username", value: account.user)
            LabeledContent("This Device", value: account.device)
            LabeledContent("Last Backup") {
                if let at = account.note.synced { Text(at, format: .relative(presentation: .named)) } else { Text("Not yet") }
            }
            if account.needsLogin {
                Button("Log In Again") { account.askAgain() }
            } else {
                Button { Task { await account.sync(.full) } } label: {
                    HStack {
                        Text(account.syncing ? account.progress ?? "Backing Up…" : "Back Up").monospacedDigit()
                        Spacer()
                        if account.syncing { ProgressView() }
                    }
                }
                .disabled(account.syncing)
                .accessibilityIdentifier("syncNow")
            }
            if let problem = account.problem { Text(problem).foregroundStyle(.red).accessibilityIdentifier("syncProblem") }
            if !account.needsLogin { Text(backedUp).font(.footnote).foregroundStyle(.secondary).accessibilityIdentifier("unbacked") }
            if !account.unsynced.isEmpty { UnsyncedList(list: account.unsynced) }
            NavigationLink("Change Password") { ChangePasswordView() }
            NavigationLink("Log Out") { LogOutView() }
            NavigationLink("Delete Account") { DeleteAccountView() }
        } header: {
            Text("Account")
        } footer: {
            Text(sharingWarning)
        }
    }

    private var backedUp: String {
        let only = account.unbacked
        if !only.isEmpty { return "Not backed up yet, so only on this device: \(only.joined(separator: ", ")). wisp backs up when you press Back Up, and when you leave it." }
        if !account.hub.live.isEmpty { return "Backed up. What you do in open profiles from now on is only on this device until the next backup." }
        return "Everything is backed up."
    }
}

private struct ChangePasswordView: View {
    @EnvironmentObject var account: AccountKeeper
    @Environment(\.dismiss) private var dismiss
    @State private var old = ""
    @State private var password = ""
    @State private var again = ""
    @State private var problem: String?
    @State private var busy = false

    var body: some View {
        Form {
            // So that a password manager knows whose password changes.
            Section {
                LabeledContent("Username", value: account.user)
                SecureField("Password now", text: $old).textContentType(.password).accessibilityIdentifier("password")
            }
            Section { NewPasswordFields(password: $password, again: $again) } footer: { Text("\(AccountKeeper.passwordMin) characters or more. The recovery code stays the same.") }
            Go(title: "Change Password", busy: busy, problem: problem, action: go)
        }
        .disabled(busy)
        .navigationTitle("Change Password")
        .navigationBarTitleDisplayMode(.inline)
        .onDisappear(perform: clear)
    }

    private func clear() { old = ""; password = ""; again = "" }

    private func go() {
        problem = AccountKeeper.refuse(password: password, again: again)
        guard problem == nil else { return }
        busy = true
        Task {
            problem = await account.changePassword(old, password)
            busy = false
            if problem == nil {
                clear()
                AccessibilityNotification.Announcement("Password changed").post()
                dismiss()
            }
        }
    }
}

private struct LogOutView: View {
    @EnvironmentObject var account: AccountKeeper
    @Environment(\.dismiss) private var dismiss
    @State private var unsaved: [String] = []
    @State private var why = ""
    @State private var busy = false
    @State private var sure = false

    var body: some View {
        Form {
            Section {
                Text("wisp backs up, then removes your profiles from this iPhone. Log in again to get them back, here or on another device.")
            } footer: {
                Text(whatStaysBehind)
            }
            if unsaved.isEmpty {
                Go(title: "Log Out", role: .destructive, busy: busy, problem: why.isEmpty ? nil : why) { go(anyway: false) }
            } else {
                Section {
                    Text("\(account.unsure ? "The backup did not get through, so your account may not have these" : "These profiles have changes that are not saved"): \(unsaved.joined(separator: ", ")).").accessibilityIdentifier("unsaved")
                    if !why.isEmpty { Text(why).foregroundStyle(.red) }
                    Button("Try Again") { go(anyway: false) }
                    Button("Log Out Anyway", role: .destructive) { sure = true }
                    Button("Cancel", role: .cancel) { dismiss() }
                }
                .disabled(busy)
            }
            if busy {
                HStack(spacing: 10) {
                    ProgressView()
                    Text(account.progress ?? "Backing Up…").monospacedDigit()
                }
            }
        }
        .navigationTitle("Log Out")
        .navigationBarTitleDisplayMode(.inline)
        .alert("Lose these changes?", isPresented: $sure) {
            Button("Log Out Anyway", role: .destructive) { go(anyway: true) }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("What is not saved is gone for good.")
        }
    }

    private func go(anyway: Bool) {
        busy = true
        Task {
            let end = await account.logOut(anyway: anyway)
            busy = false
            if case .unsaved(let names, let reason) = end { unsaved = names; why = reason }
        }
    }
}

private struct DeleteAccountView: View {
    @EnvironmentObject var account: AccountKeeper
    @State private var password = ""
    @State private var problem: String?
    @State private var busy = false
    @State private var sure = false

    var body: some View {
        Form {
            Section {
                Text("The account and every profile in it are erased from the server. This cannot be undone. The profiles on this iPhone stay, and wisp asks you to make an account for them again.")
            }
            Section { SecureField("Password", text: $password).textContentType(.password).accessibilityIdentifier("password") }
            Go(title: "Delete Account", role: .destructive, busy: busy, problem: problem) { sure = true }.disabled(password.isEmpty)
        }
        .disabled(busy)
        .navigationTitle("Delete Account")
        .navigationBarTitleDisplayMode(.inline)
        .onDisappear { password = "" }
        .alert("Delete the account \(account.user)?", isPresented: $sure) {
            Button("Delete", role: .destructive, action: go)
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This cannot be undone.")
        }
    }

    private func go() {
        busy = true
        Task {
            problem = await account.deleteAccount(password)
            busy = false
            if problem == nil { password = "" }
        }
    }
}

import Foundation
import JavaScriptCore
import WebKit

struct ConsoleLine: Identifiable, Equatable {
    enum Level: String { case log, warn, error, input, result }
    let id: Int
    let level: Level
    let text: String
}

/// What the console under one page holds. A page can write lines into it and nothing else: what reaches wisp is shown
/// as text and never acted on.
@MainActor
final class ConsoleLog: NSObject, ObservableObject, WKScriptMessageHandler {
    static let mostLines = 500, mostText = 4000

    /// The name its hook posts to, made anew for each console.
    let channel = "c" + UUID().uuidString.filter { $0 != "-" }.prefix(14)
    private(set) var lines: [ConsoleLine] = []
    private var count = 0
    private var telling = false

    func add(_ level: ConsoleLine.Level, _ text: String) {
        count += 1
        lines.append(ConsoleLine(id: count, level: level, text: text.count > Self.mostText ? text.prefix(Self.mostText) + "…" : text))
        if lines.count > Self.mostLines { lines.removeFirst(lines.count - Self.mostLines) }
        tell()
    }

    func clear() {
        lines = []
        tell()
    }

    /// Once for many lines that come together: a page can write thousands a second.
    private func tell() {
        guard !telling else { return }
        telling = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            MainActor.assumeIsolated {
                self?.telling = false
                self?.objectWillChange.send()
            }
        }
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let m = message.body as? [String], m.count == 2, let level = ConsoleLine.Level(rawValue: m[0]),
              level == .log || level == .warn || level == .error else { return }
        add(level, m[1])
    }
}

private enum ConsoleJS {
    static let mark = "// wisp-console\n"

    /// A value as a line of text.
    static let show = """
        v => { try {
          if (typeof v === 'string') return v;
          if (v instanceof Error) return String(v) + (v.stack ? '\\n' + v.stack : '');
          if (v instanceof Element) return v.outerHTML.slice(0, 200);
          if (v && typeof v === 'object') return JSON.stringify(v);
          return String(v);
        } catch (e) { return '(cannot be shown)'; } }
        """

    /// Passes what the page says to wisp, and leaves the page's console working. There only while the console is open.
    static func hook(_ channel: String) -> String {
        mark + """
        (() => {
          const post = window.webkit && webkit.messageHandlers && webkit.messageHandlers.\(channel);
          const key = Symbol.for('\(channel)');
          if (!post || window[key]) return;
          const show = \(show);
          const send = (level, text) => { try { post.postMessage([level, String(text).slice(0, \(ConsoleLog.mostText + 1))]) } catch (e) {} };
          const old = {}, mine = {};
          for (const n of ['log', 'info', 'debug', 'warn', 'error']) {
            old[n] = console[n];
            console[n] = mine[n] = function (...a) {
              send(n === 'warn' || n === 'error' ? n : 'log', a.map(show).join(' '));
              return old[n].apply(this, a);
            };
          }
          const off = () => {
            for (const n in old) if (console[n] === mine[n]) console[n] = old[n];
            removeEventListener('error', failed, true);
            removeEventListener('unhandledrejection', refused);
            delete window[key];
          };
          const failed = e => {
            if (off.quiet) return; // the line wisp runs: its failure is told to wisp, which says it
            if (e.message) return send('error', e.message + (e.filename ? ' (' + e.filename + ':' + e.lineno + ')' : ''));
            const at = e.target && (e.target.src || e.target.href);
            if (at) send('error', 'Failed to load ' + at);
          };
          const refused = e => send('error', 'Unhandled promise rejection: ' + show(e.reason));
          addEventListener('error', failed, true);
          addEventListener('unhandledrejection', refused);
          Object.defineProperty(window, key, { configurable: true, value: off });
        })();
        """
    }

    static func unhook(_ channel: String) -> String { "{ const off = window[Symbol.for('\(channel)')]; if (off) off(); }" }
    static func quiet(_ channel: String, _ on: Bool) -> String { "{ const off = window[Symbol.for('\(channel)')]; if (off) off.quiet = \(on); }" }

    /// Why `code` is not a script, or nil when it is one. Looked at inside wisp: nothing runs, and no page hears of it.
    static func unreadable(_ code: String) -> String? {
        guard let context = JSContext() else { return nil }
        let script = JSStringCreateWithCFString(code as CFString)
        defer { JSStringRelease(script) }
        var problem: JSValueRef?
        if JSCheckScriptSyntax(context.jsGlobalContextRef, script, nil, 1, &problem) { return nil }
        return problem.flatMap { JSValue(jsValueRef: $0, in: context)?.toString() } ?? "SyntaxError"
    }
}

extension Hub {
    /// A console under the page on screen. It hears the page from now on, and the pages that come after it.
    func openConsole() {
        guard let name = state.active, let l = live[name], l.console == nil else { return }
        let log = ConsoleLog()
        let content = l.view.configuration.userContentController
        content.add(log, contentWorld: .page, name: log.channel)
        let hook = ConsoleJS.hook(log.channel)
        content.addUserScript(WKUserScript(source: hook, injectionTime: .atDocumentStart, forMainFrameOnly: false))
        l.view.evaluateJavaScript(hook, completionHandler: nil)
        l.console = log
        publish()
    }

    func closeConsole() {
        guard let name = state.active, let l = live[name], let log = l.console else { return }
        let content = l.view.configuration.userContentController
        let others = content.userScripts.filter { !$0.source.hasPrefix(ConsoleJS.mark) }
        content.removeAllUserScripts()
        others.forEach(content.addUserScript)
        content.removeScriptMessageHandler(forName: log.channel, contentWorld: .page)
        l.view.evaluateJavaScript(ConsoleJS.unhook(log.channel), completionHandler: nil)
        l.console = nil
        publish()
    }

    /// Run `code` in the page on screen. wisp runs it, so a page that forbids scripts and eval does not stop it.
    func runInConsole(_ code: String) {
        guard let name = state.active, let l = live[name], let log = l.console,
              !code.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        log.add(.input, code)
        if let problem = ConsoleJS.unreadable(code) { return log.add(.error, problem) }
        // A bare expression is shown in full; the rest hands back what its last statement left.
        let expression = ConsoleJS.unreadable("(\n\(code)\n)") == nil
            && code.range(of: #"^\s*(async\s+)?(function|class)\b"#, options: .regularExpression) == nil
        let source = !expression ? code : """
            (v => {
              const show = \(ConsoleJS.show);
              if (v && typeof v.then === 'function') { v.then(x => console.log(show(x)), e => console.error(show(e))); return 'Promise'; }
              return show(v);
            })((
            \(code)
            ))
            """
        let view = l.view
        view.evaluateJavaScript(ConsoleJS.quiet(log.channel, true), completionHandler: nil)
        view.evaluateJavaScript(source) { value, error in
            MainActor.assumeIsolated {
                if let error = error as NSError? {
                    // It ran, and left something that cannot be handed over.
                    if error.code == WKError.javaScriptResultTypeIsUnsupported.rawValue { return log.add(.result, "(done)") }
                    log.add(.error, error.userInfo["WKJavaScriptExceptionMessage"] as? String ?? error.localizedDescription)
                } else if let value, !(value is NSNull) {
                    log.add(.result, "\(value)")
                } else {
                    log.add(.result, "undefined")
                }
            }
        }
        view.evaluateJavaScript(ConsoleJS.quiet(log.channel, false), completionHandler: nil)
    }
}

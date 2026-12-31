import SwiftUI
import UIKit

/// The console under the page: what it says, and a line to run code. The page above stays in use.
struct ConsoleView: View {
    @ObservedObject var log: ConsoleLog
    @Binding var height: CGFloat
    /// The most it may take, so that some of the page is always there.
    let most: CGFloat
    let run: (String) -> Void
    let close: () -> Void
    @State private var from: CGFloat?

    private static let least: CGFloat = 130

    private var shown: CGFloat { max(min(height, most), min(Self.least, most)) }

    var body: some View {
        VStack(spacing: 0) {
            Divider()
            HStack {
                Button("Clear") { log.clear() }
                    .frame(minWidth: 44, minHeight: 44)
                Spacer()
                Capsule().fill(Color.secondary).frame(width: 40, height: 5)
                    .frame(width: 120, height: 44)
                    .contentShape(Rectangle())
                    .gesture(DragGesture(coordinateSpace: .global)
                        .onChanged { drag in
                            let start = from ?? shown
                            from = start
                            height = max(min(start - drag.translation.height, most), Self.least)
                        }
                        .onEnded { _ in from = nil })
                    .accessibilityElement()
                    .accessibilityLabel("Console height")
                    .accessibilityAdjustableAction { height = max(min(shown + ($0 == .increment ? 80 : -80), most), Self.least) }
                Spacer()
                Button(action: close) { Image(systemName: "xmark").frame(width: 44, height: 44) }
                    .accessibilityLabel("Close Console")
            }
            .font(.footnote)
            .padding(.horizontal, 8)
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 4) {
                        ForEach(log.lines) { line in
                            Text(line.text)
                                .foregroundStyle(colour(line.level))
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 10)
                                .background(background(line.level))
                                .id(line.id)
                        }
                    }
                }
                .onChange(of: log.lines.last?.id) { _, last in if let last { scroll.scrollTo(last, anchor: .bottom) } }
                .onAppear { if let last = log.lines.last?.id { scroll.scrollTo(last, anchor: .bottom) } }
            }
            .scrollDismissesKeyboard(.interactively)
            Divider()
            HStack(spacing: 8) {
                Image(systemName: "chevron.right").foregroundStyle(.secondary).accessibilityHidden(true)
                CodeLine(run: run).fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 10)
            .frame(minHeight: 40)
        }
        .font(.system(.footnote, design: .monospaced))
        .frame(height: shown)
        .background(Color(.systemBackground))
    }

    private func colour(_ level: ConsoleLine.Level) -> Color {
        switch level {
        case .error: .red
        case .input: .secondary
        case .log, .warn, .result: .primary
        }
    }

    private func background(_ level: ConsoleLine.Level) -> Color {
        switch level {
        case .error: .red.opacity(0.08)
        case .warn: .yellow.opacity(0.18)
        case .log, .input, .result: .clear
        }
    }
}

/// A text field that types code as typed: the keyboard would otherwise curl quotes and join dashes.
private struct CodeLine: UIViewRepresentable {
    let run: (String) -> Void

    func makeUIView(context: Context) -> UITextField {
        let field = UITextField()
        field.placeholder = "Run code"
        field.accessibilityIdentifier = "consoleCode"
        field.accessibilityLabel = "Run code"
        field.font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: .monospacedSystemFont(ofSize: 13, weight: .regular))
        field.adjustsFontForContentSizeCategory = true
        field.keyboardType = .asciiCapable
        field.autocapitalizationType = .none
        field.autocorrectionType = .no
        field.spellCheckingType = .no
        field.smartQuotesType = .no
        field.smartDashesType = .no
        field.smartInsertDeleteType = .no
        field.returnKeyType = .go
        field.delegate = context.coordinator
        field.setContentHuggingPriority(.defaultLow, for: .horizontal)
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return field
    }

    func updateUIView(_ field: UITextField, context: Context) { context.coordinator.run = run }
    func makeCoordinator() -> Coordinator { Coordinator(run) }

    final class Coordinator: NSObject, UITextFieldDelegate {
        var run: (String) -> Void
        init(_ run: @escaping (String) -> Void) { self.run = run }
        func textFieldShouldReturn(_ field: UITextField) -> Bool {
            run(field.text ?? "")
            field.text = ""
            return false // the keyboard stays for the next line
        }
    }
}

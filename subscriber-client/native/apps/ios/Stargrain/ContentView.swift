import SwiftUI

/// The main screen: the desktop panel's content and wording, all from the Rust core.
struct ContentView: View {
    @Environment(\.scenePhase) private var phase
    @State private var panel: [String: Any] = [:]
    @State private var summary: [String: Any] = [:]
    @State private var testing = false
    @State private var message: String?
    @State private var coreField = ""

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                header
                Divider().overlay(Color.sgLine)
                section { lastResult }
                section { total }
                section {
                    SectionTitle(text: "How to measure")
                    Note(text: "In Claude, ChatGPT or Gemini, select and copy a reply or a conversation, then share the text to “Measure with Stargrain” from the share sheet. Only the number of characters is used; the text stays on your iPhone.")
                }
                section { coreAddress }
                Text("Open source · github.com/AIforEcology/stardust").font(.system(size: 11))
                    .foregroundStyle(Color.sgMuted).padding(14)
            }
        }
        .background(Color.sgBg.ignoresSafeArea())
        .task { await refresh() }
        .onChange(of: phase) { _, p in if p == .active { Task { await refresh() } } }
    }

    private var header: some View {
        HStack {
            Text("Stargrain").font(.system(size: 17, weight: .semibold)).foregroundStyle(Color.sgAccent)
            Text("v\(panel["version"] as? String ?? "")").font(.system(size: 11)).foregroundStyle(Color.sgMuted)
            Spacer()
            Button(testing ? "Sending…" : "Test") {
                testing = true
                Task {
                    let r = await Core.json { $0.sendTest() }
                    message = (r["ok"] as? Bool == true) ? nil : r["error"] as? String
                    testing = false
                    await refresh()
                }
            }
            .buttonStyle(.bordered).tint(.sgText).disabled(testing)
        }
        .padding(14)
    }

    @ViewBuilder private var lastResult: some View {
        SectionTitle(text: "Last result")
        let last = panel["last"] as? [String: Any]
        let code = last?["code"] as? String
        Text(code ?? "–").font(.system(size: 28, weight: .bold, design: .monospaced))
            .foregroundStyle(Color.grade(code))
        if let last {
            Text(last["sji"] as? String ?? "").font(.system(size: 10, design: .monospaced))
                .foregroundStyle(Color.sgMuted)
            RowsWithMore(rows: last["rows"] as? [[String: Any]] ?? [], more: last["more"] as? [[String: Any]] ?? [])
        } else {
            Note(text: "Nothing measured yet. Share a conversation from an AI app to Stargrain, or press Test.")
        }
        if let err = message ?? (panel["error"] as? String) { Note(text: err, color: .sgWarn) }
    }

    @ViewBuilder private var total: some View {
        SectionTitle(text: "Your total")
        if summary.isEmpty {
            Note(text: "Loading…")
        } else if let err = summary["error"] as? String {
            Note(text: err, color: .sgWarn)
        } else {
            RowsWithMore(rows: summary["rows"] as? [[String: Any]] ?? [], more: summary["more"] as? [[String: Any]] ?? [])
        }
    }

    @ViewBuilder private var coreAddress: some View {
        SectionTitle(text: "Stargrain Core")
        TextField("Core address", text: $coreField)
            .textFieldStyle(.roundedBorder).keyboardType(.URL).textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .onSubmit {
                let url = coreField
                Task {
                    let r = await Task.detached { () -> String? in
                        do { _ = try Core.shared?.setCore(url: url); return nil } catch { return "\(error)" }
                    }.value
                    message = r
                    await refresh()
                }
            }
        if let n = panel["outbox"] as? Int, n > 0 {
            Note(text: "\(n) \(n == 1 ? "event is" : "events are") waiting to be sent.")
        }
    }

    private func section<C: View>(@ViewBuilder _ content: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 2) { content() }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 14).padding(.vertical, 10)
            .overlay(alignment: .bottom) { Divider().overlay(Color.sgLine) }
    }

    private func refresh() async {
        _ = await Core.json { core in "{\"sent\": \(core.flush())}" }
        panel = await Core.json { $0.panel() }
        summary = await Core.json { $0.summary() }
        if coreField.isEmpty {
            coreField = (panel["core"] as? String) ?? (panel["default_core"] as? String) ?? ""
        }
    }
}

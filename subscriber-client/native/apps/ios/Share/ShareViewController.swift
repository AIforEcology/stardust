import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// The share-sheet extension ("Measure with Stargrain"). Shows what it will count, and records an
/// Estimated event only when the user taps Record. The shared text is never stored or sent.
final class ShareViewController: UIViewController {
    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(Color.sgBg)
        Task { @MainActor in
            let text = await sharedText()
            let host = UIHostingController(rootView: ShareView(text: text) { [weak self] in
                self?.extensionContext?.completeRequest(returningItems: nil)
            })
            addChild(host)
            host.view.frame = view.bounds
            host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            host.view.backgroundColor = .clear
            view.addSubview(host.view)
            host.didMove(toParent: self)
        }
    }

    /// The plain text shared, or a URL's text when only a link was shared (which the core refuses
    /// with a note saying to share the text).
    private func sharedText() async -> String {
        let providers = (extensionContext?.inputItems as? [NSExtensionItem] ?? [])
            .flatMap { $0.attachments ?? [] }
        for p in providers where p.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
            if let s = try? await p.loadItem(forTypeIdentifier: UTType.plainText.identifier) as? String {
                return s
            }
        }
        for p in providers where p.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
            if let u = try? await p.loadItem(forTypeIdentifier: UTType.url.identifier) as? URL {
                return u.absoluteString
            }
        }
        return ""
    }
}

struct ShareView: View {
    let text: String
    let done: () -> Void
    @State private var inspected: [String: Any] = [:]
    @State private var apps: [[String: Any]] = []
    @State private var appId: String?
    @State private var result: [String: Any]?
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Measure with Stargrain").font(.system(size: 17, weight: .semibold))
                .foregroundStyle(Color.sgAccent)
            if let err = inspected["error"] as? String {
                Note(text: err, color: .sgWarn)
                Spacer()
                Button("Close", action: done).buttonStyle(.bordered).tint(.sgText)
            } else if !inspected.isEmpty {
                let inChars = inspected["input_chars"] as? Int ?? 0
                let outChars = inspected["output_chars"] as? Int ?? 0
                Note(text: "Your words: \(inChars.formatted()) characters · AI reply: \(outChars.formatted()) characters. Counted as estimated tokens; the text isn't stored or sent.")
                Text("Which AI app?").font(.system(size: 12)).foregroundStyle(Color.sgMuted).padding(.top, 8)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 100))], spacing: 6) {
                    ForEach(Array(apps.enumerated()), id: \.offset) { _, a in
                        let id = a["id"] as? String ?? ""
                        Button(a["name"] as? String ?? id) { appId = id }
                            .buttonStyle(.bordered)
                            .tint(appId == id ? .sgAccent : .sgMuted)
                    }
                }
                if let r = result {
                    if r["ok"] as? Bool == true {
                        Note(text: "Recorded: \(r["code"] as? String ?? "")", color: .sgAccent)
                    } else {
                        Note(text: r["error"] as? String ?? "", color: .sgWarn)
                    }
                }
                Spacer()
                HStack {
                    Spacer()
                    Button(result?["ok"] as? Bool == true ? "Done" : "Cancel", action: done)
                        .buttonStyle(.bordered).tint(.sgText)
                    if result?["ok"] as? Bool != true {
                        Button(busy ? "Recording…" : "Record") {
                            guard let id = appId else { return }
                            busy = true
                            let t = text
                            Task {
                                result = await Core.json { $0.recordShared(appId: id, text: t, modelLabel: nil) }
                                busy = false
                            }
                        }
                        .buttonStyle(.borderedProminent).tint(.sgAccent).disabled(appId == nil || busy)
                    }
                }
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Color.sgBg)
        .task {
            let t = text
            inspected = await Core.json { $0.inspectShared(text: t, sourcePackage: nil) }
            if let id = inspected["app_id"] as? String { appId = id }
            let list = await Task.detached { Core.shared?.apps() ?? "[]" }.value
            apps = (try? JSONSerialization.jsonObject(with: Data(list.utf8)) as? [[String: Any]]) ?? []
        }
    }
}

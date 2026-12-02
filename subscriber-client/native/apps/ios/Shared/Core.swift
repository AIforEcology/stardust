import Foundation

/// The one Rust core for this process. The app and the share extension keep their state in the
/// shared app group, so both use the same install and the same latest result.
enum Core {
    static let shared: Stargrain? = {
        let fm = FileManager.default
        let dir = fm.containerURL(forSecurityApplicationGroupIdentifier: "group.org.aifore.stargrain")
            ?? fm.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        return try? Stargrain(stateDir: dir.path, clientKind: "ios")
    }()

    /// Run a core call off the main thread and decode its JSON answer.
    static func json(_ call: @escaping (Stargrain) -> String) async -> [String: Any] {
        await Task.detached {
            guard let core = shared,
                  let data = call(core).data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            else { return ["error": "Stargrain couldn't start."] }
            return obj
        }.value
    }
}

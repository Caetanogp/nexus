import CryptoKit
import Foundation

/// Where Siri, Shortcuts and the controls leave their work for the app. Words and links become an import in the Share
/// inbox (the `import.json` of `targets/share/ShareInbox.swift`), so the app's review (`src/app/(app)/(main)/shared.tsx`)
/// opens them as for the Share sheet. Other actions are one request file that the app takes once, when someone is signed
/// in (`src/system-actions.ts`). Nothing here uploads anything or calls a model.
///
/// This file is in the app and in the controls extension (`_shared`). The numbers are the Share inbox's;
/// `src/system-actions.test.ts` checks that they agree.
enum NexusIntake {
  static let appGroup = "group.xyz.nexus.ios"
  static let imports = 5
  static let textCharacters = 20_000
  static let urls = 10
  static let days = 7

  /// The app's module (`modules/share-inbox`) tells the app to look again when an action runs in the app's process.
  static let posted = Notification.Name("xyz.nexus.intake")

  /// What the app does next: open a new chat, or open a new chat and then the camera.
  enum Action: String {
    case ask
    case photo
  }

  enum Failure: Error, CustomLocalizedStringResourceConvertible {
    case unavailable
    case full

    var localizedStringResource: LocalizedStringResource {
      switch self {
      case .unavailable:
        return "Nexus couldn't keep this. Open Nexus and try again."
      case .full:
        return "Nexus already holds \(imports) saved items. Open Nexus to continue with them or discard them."
      }
    }
  }

  private static var group: URL? {
    FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup)
  }

  /// Keeps one action for the app. A newer action replaces an older one, so the app does it once.
  static func request(_ action: Action) throws {
    guard let group else { throw Failure.unavailable }
    let request: [String: Any] = ["version": 1, "action": action.rawValue, "createdAt": ISO8601DateFormatter().string(from: Date())]
    let data = try JSONSerialization.data(withJSONObject: request)
    try data.write(to: group.appendingPathComponent("intent-request.json"), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    tellApp()
  }

  /// Keeps words and web links in the Share inbox as an unsent import. The same words and links again keep one import.
  /// Text past the inbox's limit is cut, and the import says so: the review shows it before the person continues.
  static func save(text: String, links: [URL]) throws {
    guard let group else { throw Failure.unavailable }
    let cut = text.count > textCharacters
    let text = String(text.prefix(textCharacters))
    var urls: [String] = []
    for link in links where ["http", "https"].contains(link.scheme?.lowercased() ?? "") && !urls.contains(link.absoluteString) {
      urls.append(link.absoluteString)
    }
    let extraLinks = max(0, urls.count - Self.urls)
    urls = Array(urls.prefix(Self.urls))
    // `cut` is a reason of `src/share-inbox.ts`; the Share extension says it in its own sheet instead.
    let left = [cut ? "The rest of the text" : nil, extraLinks == 0 ? nil : extraLinks == 1 ? "1 more link" : "\(extraLinks) more links"].compactMap { $0 }
    let skipped: [[String: String]] = left.isEmpty ? [] : [["name": left.joined(separator: " and "), "reason": "cut"]]

    let files = FileManager.default
    let root = group.appendingPathComponent("ShareInbox", isDirectory: true)
    do {
      try files.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.protectionKey: FileProtectionType.complete])
    } catch {
      throw Failure.unavailable
    }
    let print = fingerprint(text: text, urls: urls)
    let waiting = waitingFingerprints(in: root)
    if waiting.contains(print) {
      tellApp()
      return
    }
    if waiting.count >= imports { throw Failure.full }

    let id = UUID().uuidString
    let partial = root.appendingPathComponent("\(id).partial", isDirectory: true)
    do {
      try files.createDirectory(at: partial, withIntermediateDirectories: false, attributes: [.protectionKey: FileProtectionType.complete])
      let manifest: [String: Any] = [
        "version": 1,
        "id": id,
        "createdAt": ISO8601DateFormatter().string(from: Date()),
        "account": signedInAccount(group) ?? NSNull(),
        "fingerprint": print,
        "text": text,
        "urls": urls,
        "images": [Any](),
        "skipped": skipped,
      ]
      let data = try JSONSerialization.data(withJSONObject: manifest)
      try data.write(to: partial.appendingPathComponent("import.json"), options: [.atomic, .completeFileProtection])
      try files.moveItem(at: partial, to: root.appendingPathComponent(id, isDirectory: true))
    } catch {
      try? files.removeItem(at: partial)
      throw Failure.unavailable
    }
    tellApp()
  }

  /// The Share extension's fingerprint for an import with no photos (`SharedContent.fingerprint`).
  static func fingerprint(text: String, urls: [String]) -> String {
    var hash = SHA256()
    for part in [text] + urls {
      hash.update(data: Data(part.utf8))
      hash.update(data: Data([0]))
    }
    return hash.finalize().map { String(format: "%02x", $0) }.joined()
  }

  /// The fingerprints of the imports that still wait. The app and the Share extension remove the others.
  private static func waitingFingerprints(in root: URL) -> [String] {
    let entries = (try? FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? []
    let oldest = Date().addingTimeInterval(-Double(days) * 24 * 60 * 60)
    return entries.compactMap { entry in
      guard !entry.lastPathComponent.hasSuffix(".partial"),
            let data = try? Data(contentsOf: entry.appendingPathComponent("import.json")),
            let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
            let created = (object["createdAt"] as? String).flatMap({ ISO8601DateFormatter().date(from: $0) }),
            created >= oldest
      else { return nil }
      return object["fingerprint"] as? String ?? ""
    }
  }

  /// The account the app says is signed in (`setAccount` in the module); nil when no one is.
  private static func signedInAccount(_ group: URL) -> String? {
    guard let data = try? Data(contentsOf: group.appendingPathComponent("share-account.json")),
          let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let key = object["key"] as? String, !key.isEmpty
    else { return nil }
    return key
  }

  private static func tellApp() {
    NotificationCenter.default.post(name: posted, object: nil)
  }
}

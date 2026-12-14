import AppIntents
import Foundation

// The actions Siri, Shortcuts, Spotlight and the controls run. Each one opens Nexus: the phone must be unlocked, and
// the app shows what was asked as an unsent draft. Nothing is sent, and no model is called, until the person taps Send.
// This file is in the app and in the controls extension (`_shared`): a control's action that opens the app must be in
// both. The app's Siri phrases are in `plugins/app-shortcuts/NexusAppShortcuts.swift`.

struct OpenNexusIntent: AppIntent {
  static let title: LocalizedStringResource = "Open Nexus"
  static let description = IntentDescription("Opens Nexus where you left it.")
  static let openAppWhenRun = true
  static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication

  init() {}

  @MainActor
  func perform() async throws -> some IntentResult {
    .result()
  }
}

struct AskNexusIntent: AppIntent {
  static let title: LocalizedStringResource = "Ask Nexus"
  static let description = IntentDescription(
    "Opens a question to Nexus as an unsent draft, with the text or link you give. Nothing is sent until you tap Send."
  )
  static let openAppWhenRun = true
  static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication

  @Parameter(title: "Question")
  var question: String?

  @Parameter(title: "Link")
  var link: URL?

  static var parameterSummary: some ParameterSummary {
    Summary("Ask Nexus \(\.$question)") {
      \.$link
    }
  }

  init() {}

  @MainActor
  func perform() async throws -> some IntentResult {
    let text = question?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    let links = link.map { [$0] } ?? []
    if text.isEmpty && links.isEmpty {
      try NexusIntake.request(.ask)
    } else {
      try NexusIntake.save(text: text, links: links)
    }
    return .result()
  }
}

struct AnalyzePhotoIntent: AppIntent {
  static let title: LocalizedStringResource = "Analyze Photo with Nexus"
  static let description = IntentDescription(
    "Opens the camera in a new Nexus chat. The photo you take goes in your message. Nothing is sent until you tap Send."
  )
  static let openAppWhenRun = true
  static let authenticationPolicy = IntentAuthenticationPolicy.requiresAuthentication

  init() {}

  @MainActor
  func perform() async throws -> some IntentResult {
    try NexusIntake.request(.photo)
    return .result()
  }
}

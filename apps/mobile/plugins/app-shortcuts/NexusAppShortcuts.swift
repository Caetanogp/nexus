import AppIntents

/// The phrases that run Nexus's actions from Siri, and the actions Spotlight and the Shortcuts app show. The app has
/// one provider, in the app only: `plugins/with-app-shortcuts.js` adds this file to the app's target at prebuild. The
/// actions are in `targets/controls/_shared/NexusIntents.swift`.
struct NexusAppShortcuts: AppShortcutsProvider {
  static var appShortcuts: [AppShortcut] {
    AppShortcut(
      intent: AskNexusIntent(),
      phrases: ["Ask \(.applicationName)", "Start a question in \(.applicationName)"],
      shortTitle: "Ask Nexus",
      systemImageName: "text.bubble"
    )
    AppShortcut(
      intent: AnalyzePhotoIntent(),
      phrases: ["Analyze a photo with \(.applicationName)", "Take a photo for \(.applicationName)"],
      shortTitle: "Analyze Photo",
      systemImageName: "camera"
    )
    AppShortcut(
      intent: OpenNexusIntent(),
      phrases: ["Go to \(.applicationName)"],
      shortTitle: "Open Nexus",
      systemImageName: "arrow.up.forward.app"
    )
  }
}

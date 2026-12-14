import AppIntents
import SwiftUI
import WidgetKit

/// The controls people add to Control Center, the Lock Screen and the Action button (iOS 18 and later). Each one runs
/// an action of `_shared/NexusIntents.swift`, which opens Nexus after the phone is unlocked. A control shows only its
/// name and symbol: no content of the person's.
@main
struct NexusControls: WidgetBundle {
  var body: some Widget {
    AskNexusControl()
    AnalyzePhotoControl()
    OpenNexusControl()
  }
}

struct AskNexusControl: ControlWidget {
  var body: some ControlWidgetConfiguration {
    StaticControlConfiguration(kind: "xyz.nexus.control.ask") {
      ControlWidgetButton(action: AskNexusIntent()) {
        Label("Ask Nexus", systemImage: "text.bubble")
      }
    }
    .displayName("Ask Nexus")
    .description("Opens a new chat in Nexus.")
  }
}

struct AnalyzePhotoControl: ControlWidget {
  var body: some ControlWidgetConfiguration {
    StaticControlConfiguration(kind: "xyz.nexus.control.photo") {
      ControlWidgetButton(action: AnalyzePhotoIntent()) {
        Label("Analyze Photo", systemImage: "camera")
      }
    }
    .displayName("Analyze Photo")
    .description("Opens the camera in a new Nexus chat.")
  }
}

struct OpenNexusControl: ControlWidget {
  var body: some ControlWidgetConfiguration {
    StaticControlConfiguration(kind: "xyz.nexus.control.open") {
      ControlWidgetButton(action: OpenNexusIntent()) {
        Label("Nexus", systemImage: "arrow.up.forward.app")
      }
    }
    .displayName("Open Nexus")
    .description("Opens Nexus.")
  }
}

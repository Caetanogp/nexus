/**
 * The controls extension: Ask Nexus, Analyze Photo and Open Nexus for Control Center, the Lock Screen and the Action
 * button. Controls need iOS 18, so the extension does too; on iOS 16 and 17 the app works without it, and Siri and
 * Shortcuts keep their actions. `@bacons/apple-targets` makes it an Xcode target at prebuild, so `ios/` stays generated.
 * The files in `_shared/` are in the app too: a control's action that opens the app must be in both. It shares the
 * app's App Group (`app.json`). Signing and the App Group's provisioning are EAS Build's.
 *
 * @type {import('@bacons/apple-targets/app.plugin').ConfigFunction}
 */
module.exports = (config) => ({
  type: "widget",
  name: "NexusControls",
  displayName: "Nexus",
  bundleIdentifier: ".controls",
  deploymentTarget: "18.0",
  frameworks: ["SwiftUI", "WidgetKit", "AppIntents"],
  entitlements: {
    "com.apple.security.application-groups": config.ios.entitlements["com.apple.security.application-groups"],
  },
});

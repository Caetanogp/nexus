const fs = require("node:fs");
const path = require("node:path");
const { IOSConfig, withDangerousMod, withXcodeProject } = require("expo/config-plugins");

const FILE = "NexusAppShortcuts.swift";
const SOURCE = path.join(__dirname, "app-shortcuts", FILE);

/**
 * Adds the app's Siri phrases (`app-shortcuts/NexusAppShortcuts.swift`) to the app's target only. An app has one
 * phrase provider, so it can't go in `targets/controls/_shared/`, which is also in the controls extension.
 */
module.exports = function withAppShortcuts(config) {
  config = withDangerousMod(config, [
    "ios",
    (modConfig) => {
      const name = IOSConfig.XcodeUtils.getProjectName(modConfig.modRequest.projectRoot);
      fs.copyFileSync(SOURCE, path.join(modConfig.modRequest.platformProjectRoot, name, FILE));
      return modConfig;
    },
  ]);
  return withXcodeProject(config, (modConfig) => {
    const name = IOSConfig.XcodeUtils.getProjectName(modConfig.modRequest.projectRoot);
    const filepath = `${name}/${FILE}`;
    if (!modConfig.modResults.hasFile(filepath)) {
      IOSConfig.XcodeUtils.addBuildSourceFileToGroup({ filepath, groupName: name, project: modConfig.modResults });
    }
    return modConfig;
  });
};

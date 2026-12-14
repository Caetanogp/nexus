// Route files a build leaves out of its bundle (App Review 5.6 and 2.3.1: a store build ships no screen it has turned
// off). Expo Router lists its routes with Metro's require.context, which reads Metro's file map, and the file map skips
// what `resolver.blockList` matches. So a blocked route file is not a route and none of its code or words are bundled.
// Nothing may import a blocked file, or the bundle fails to resolve it.
const path = require("node:path");

/** The same reading as the app's `guestEnabled`. */
const on = (flag) => flag?.trim().toLowerCase() === "on";

/**
 * The files and folders under src/app (a folder ends in "/") that a build with this environment leaves out:
 * guest mode unless its flag is on, and the development screens in a production bundle.
 */
function hiddenRoutes(env) {
  const hidden = [];
  if (!on(env.EXPO_PUBLIC_NEXUS_GUEST)) hidden.push("guest.tsx");
  if (env.NODE_ENV === "production") hidden.push("dev/", "diagnostics/");
  return hidden;
}

const escape = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** One pattern per hidden route, on the absolute path of `appDir` (src/app). No flags: Metro joins them with its own. */
function routeBlockList(appDir, env) {
  const root = path.resolve(appDir).split(/[\\/]/).map(escape).join("[\\\\/]");
  return hiddenRoutes(env).map((route) => {
    const folder = route.endsWith("/");
    const rest = route.replace(/\/$/, "").split("/").map(escape).join("[\\\\/]");
    return new RegExp(`^${root}[\\\\/]${rest}${folder ? "[\\\\/]" : "$"}`);
  });
}

module.exports = { hiddenRoutes, routeBlockList };

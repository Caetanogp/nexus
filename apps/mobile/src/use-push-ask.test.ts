// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

// The app asks for notifications once, and only when Gateway can push to this phone's platform (App Review 5.6).

const fixture = vi.hoisted(() => ({
  artifacts: undefined as unknown,
  stored: new Map<string, unknown>(),
  request: undefined as unknown as ReturnType<typeof vi.fn>,
}));
vi.mock("expo-notifications", () => ({
  setNotificationHandler: () => undefined,
  getPermissionsAsync: async () => ({ granted: false, canAskAgain: true }),
  requestPermissionsAsync: (...args: unknown[]) => fixture.request(...args),
}));
vi.mock("expo-router", () => ({ router: {}, usePathname: () => "/", useGlobalSearchParams: () => ({}) }));
vi.mock("react-native", () => ({ AppState: { addEventListener: () => ({ remove: () => undefined }) }, Platform: { OS: "ios" } }));
vi.mock("./auth", () => {
  const stored = { load: () => fixture.stored.get("push-asked"), save: (value: unknown) => fixture.stored.set("push-asked", value) };
  return { useAuth: () => ({ artifacts: fixture.artifacts }), useStored: () => stored };
});
vi.mock("./use-device-notices", () => ({ checkDeviceNotices: () => undefined }));

const { usePushAsk } = await import("./use-push");

let root: Root;
function Screen() {
  usePushAsk();
  return null;
}
const render = () => act(async () => root.render(createElement(Screen)));
const signIn = (ios: boolean) => {
  fixture.artifacts = { phonePushSettings: vi.fn(async () => ({ available: { ios, android: true }, needsYou: true, finished: false })) };
};

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  root = createRoot(document.createElement("div"));
  fixture.stored.clear();
  fixture.request = vi.fn(async () => ({ granted: false, canAskAgain: false }));
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.unstubAllGlobals();
});

it("asks nothing while Gateway cannot push to this platform, then asks once when it can", async () => {
  signIn(false);
  await render();
  expect(fixture.request).not.toHaveBeenCalled();
  expect(fixture.stored.get("push-asked")).toBeUndefined();

  signIn(true);
  await render();
  expect(fixture.request).toHaveBeenCalledTimes(1);

  signIn(true);
  await render();
  expect(fixture.request).toHaveBeenCalledTimes(1);
});

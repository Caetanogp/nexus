// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

// A tap on a push lands once: a new sign-in client (a token refresh, an org switch) does not open the same push again,
// and a push for the screen in front opens no second copy of it.

type Response = { notification: { request: { identifier: string; content: { data: unknown }; trigger: null } } };
const fixture = vi.hoisted(() => ({
  artifacts: undefined as unknown,
  last: null as unknown,
  tap: undefined as ((response: unknown) => void) | undefined,
  pathname: "/inbox",
  params: {} as Record<string, string>,
  push: undefined as unknown as ReturnType<typeof vi.fn>,
  clear: undefined as unknown as ReturnType<typeof vi.fn>,
  check: undefined as unknown as ReturnType<typeof vi.fn>,
}));
vi.mock("expo-notifications", () => ({
  setNotificationHandler: () => undefined,
  getPermissionsAsync: async () => ({ granted: false }),
  addPushTokenListener: () => ({ remove: () => undefined }),
  getLastNotificationResponseAsync: async () => fixture.last,
  addNotificationResponseReceivedListener: (listener: (response: unknown) => void) => {
    fixture.tap = listener;
    return { remove: () => undefined };
  },
  clearLastNotificationResponse: (...args: unknown[]) => fixture.clear(...args),
}));
vi.mock("expo-router", () => ({
  router: { push: (...args: unknown[]) => fixture.push(...args) },
  usePathname: () => fixture.pathname,
  useGlobalSearchParams: () => fixture.params,
}));
vi.mock("react-native", () => ({ AppState: { addEventListener: () => ({ remove: () => undefined }) }, Platform: { OS: "ios" } }));
vi.mock("./auth", () => ({ useAuth: () => ({ artifacts: fixture.artifacts }), useStored: () => ({ load: () => true, save: () => undefined }) }));
vi.mock("./use-device-notices", () => ({ checkDeviceNotices: (...args: unknown[]) => fixture.check(...args) }));

const { usePush } = await import("./use-push");

let root: Root;
function App() {
  usePush();
  return null;
}
const render = () => act(async () => root.render(createElement(App)));
const signIn = () => { fixture.artifacts = { markNotificationRead: vi.fn(async () => undefined), notifications: vi.fn() }; };
const push = (identifier: string, data: Record<string, string>): Response => ({ notification: { request: { identifier, content: { data }, trigger: null } } });
const session = (thread: string) => ({ pathname: "/cloud-sessions/[id]", params: { id: "cm_1", thread } });

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  root = createRoot(document.createElement("div"));
  fixture.push = vi.fn();
  fixture.clear = vi.fn(() => { fixture.last = null; });
  fixture.check = vi.fn();
  fixture.last = null;
  fixture.pathname = "/inbox";
  fixture.params = {};
  signIn();
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.unstubAllGlobals();
});

it("lands the push the app opened from once, and forgets it, though the sign-in's client changes", async () => {
  fixture.last = push("n_1", { machineId: "cm_1", threadId: "t_1" });
  // The system keeps answering the same push until it is cleared.
  fixture.clear = vi.fn();
  await render();
  expect(fixture.push).toHaveBeenCalledTimes(1);
  expect(fixture.push).toHaveBeenCalledWith(session("t_1"));
  expect(fixture.clear).toHaveBeenCalledTimes(1);

  // A token refresh or an org switch gives a new client: the effect reads the last push again.
  signIn();
  await render();
  signIn();
  await render();
  expect(fixture.push).toHaveBeenCalledTimes(1);
});

it("opens a tapped push once, and nothing for the session already in front", async () => {
  await render();
  await act(async () => fixture.tap?.(push("n_2", { machineId: "cm_1", threadId: "t_1" })));
  await act(async () => fixture.tap?.(push("n_2", { machineId: "cm_1", threadId: "t_1" })));
  expect(fixture.push).toHaveBeenCalledTimes(1);
  expect(fixture.clear).toHaveBeenCalled();

  fixture.pathname = "/cloud-sessions/cm_1";
  fixture.params = { id: "cm_1", thread: "t_1" };
  await render();
  await act(async () => fixture.tap?.(push("n_3", { kind: "sessions.needs_you", machineId: "cm_1", threadId: "t_1" })));
  expect(fixture.push).toHaveBeenCalledTimes(1);
  // Another thread on the same machine is another screen.
  await act(async () => fixture.tap?.(push("n_4", { machineId: "cm_1", threadId: "t_2" })));
  expect(fixture.push).toHaveBeenLastCalledWith(session("t_2"));
});

it("opens the device notice for a push about a new device or a reset, and no screen", async () => {
  await render();
  await act(async () => fixture.tap?.(push("n_5", { kind: "devices.new", deviceId: "dev_new" })));
  await act(async () => fixture.tap?.(push("n_6", { kind: "devices.reset", resetId: "drs_1" })));
  expect(fixture.check).toHaveBeenCalledTimes(2);
  expect(fixture.push).not.toHaveBeenCalled();
});

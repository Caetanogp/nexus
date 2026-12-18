import type { createArtifactsClient } from "@nexus/kit";
import * as Notifications from "expo-notifications";
import { router, useGlobalSearchParams, usePathname } from "expo-router";
import { useEffect, useRef } from "react";
import { AppState, Platform } from "react-native";
import { useAuth, useStored } from "./auth";
import { itemLanding, onScreen, pushData, pushLanding, type Screen } from "./push";
import { registerPushDevice } from "./push-device";
import { checkDeviceNotices } from "./use-device-notices";

type Artifacts = ReturnType<typeof createArtifactsClient>;

/** Android's channel for sessions (`app.json`'s `defaultChannel`): a push that names none lands in it. */
const CHANNEL = "sessions";
/** How often coming to the front registers the token again, so Gateway keeps it as seen. */
const REFRESH_MS = 6 * 60 * 60_000;

// A push that comes while the app is in front shows as a banner too: the person may be on another screen.
Notifications.setNotificationHandler({
  handleNotification: async () => ({ shouldShowBanner: true, shouldShowList: true, shouldPlaySound: true, shouldSetBadge: false }),
});

/**
 * Registers this phone's push token with the sign-in's Gateway, once the person allowed notifications. Android needs
 * the build's Firebase file (`app.config.ts`); without it, the token does not come, and nothing registers.
 */
async function registerThisPhone(artifacts: Artifacts): Promise<void> {
  const permission = await Notifications.getPermissionsAsync();
  if (!permission.granted) return;
  if (Platform.OS === "android") {
    await Notifications.setNotificationChannelAsync(CHANNEL, { name: "Sessions that need you", importance: Notifications.AndroidImportance.HIGH });
  }
  const token = await Notifications.getDevicePushTokenAsync();
  if (typeof token.data === "string" && token.data) await registerPushDevice(artifacts, Platform.OS === "ios" ? "ios" : "android", token.data);
}

/**
 * Push for the signed-in app: this phone registers as the sign-in's push device, and a tap on a push lands on
 * the exact thing waiting: a cloud session with its requests open, else the inbox item's screen, else the Inbox. A
 * push the app opened from (`getLastNotificationResponseAsync`) lands once, and a push for the screen in front opens
 * nothing.
 */
export function usePush() {
  const { artifacts } = useAuth();
  useEffect(() => {
    if (!artifacts) return;
    let current = true;
    let last = 0;
    const attempt = () => {
      last = Date.now();
      void registerThisPhone(artifacts).catch(() => undefined);
    };
    attempt();
    const tokens = Notifications.addPushTokenListener(() => { if (current) attempt(); });
    const foreground = AppState.addEventListener("change", (state) => {
      if (current && state === "active" && Date.now() - last > REFRESH_MS) attempt();
    });
    return () => { current = false; tokens.remove(); foreground.remove(); };
  }, [artifacts]);

  // The screen in front, so a push for it opens no second copy.
  const pathname = usePathname();
  const params = useGlobalSearchParams();
  const here = useRef({ pathname, params });
  here.current = { pathname, params };
  // Kept across sign-in changes (a token refresh, an org switch), so a push lands once.
  const landed = useRef(new Set<string>());

  useEffect(() => {
    if (!artifacts) return;
    const go = (target: Screen | "/inbox") => {
      if (!onScreen(target, here.current.pathname, here.current.params)) router.push(target);
    };
    const land = (response: Notifications.NotificationResponse | null) => {
      if (!response) return;
      const request = response.notification.request;
      if (landed.current.has(request.identifier)) return;
      landed.current.add(request.identifier);
      // The system keeps the push the app opened from: forget it, so the next read does not land on it again.
      try { Notifications.clearLastNotificationResponse(); } catch { /* Not on this platform. */ }
      const trigger = request.trigger as { payload?: unknown; remoteMessage?: { data?: unknown } } | null;
      const data = pushData(request.content.data, trigger?.payload, trigger?.remoteMessage?.data);
      if (data.eventId) void artifacts.markNotificationRead(data.eventId).catch(() => undefined);
      const landing = pushLanding(data);
      if (landing.kind === "devices") checkDeviceNotices();
      else if (landing.kind === "screen") go(landing.target);
      else if (landing.kind === "inbox") go("/inbox");
      else {
        void artifacts.notifications({ group: "my_sessions" }).then(
          (page) => go(itemLanding(page.items, landing.eventId)),
          () => go("/inbox"),
        );
      }
    };
    void Notifications.getLastNotificationResponseAsync().then(land, () => undefined);
    const taps = Notifications.addNotificationResponseReceivedListener(land);
    return () => taps.remove();
  }, [artifacts]);
}

/**
 * Asks the system for notifications, when the person turns Push on in Notification settings, and registers this phone
 * once they are allowed. Resolves whether this phone shows pushes: `false` after a "Don't Allow", which only the
 * system's Settings can change. Never rejects.
 */
export async function askForPush(artifacts: Artifacts): Promise<boolean> {
  try {
    let permission = await Notifications.getPermissionsAsync();
    if (!permission.granted && permission.canAskAgain) permission = await Notifications.requestPermissionsAsync();
    if (permission.granted) await registerThisPhone(artifacts).catch(() => undefined);
    return permission.granted;
  } catch {
    return false;
  }
}

/**
 * Whether Gateway sends push to phones. Not yet: its sender is Web Push only, and it refuses an iOS or Android device.
 * Until it sends, the app asks for no notifications: a permission with no use fails App Review (5.1.1). Turn this on
 * with the phone sender, and change `PUSH_WHERE` (`inbox.ts`) with it.
 */
const PHONE_PUSH: boolean = false;

/**
 * Asks once for notifications, where they make sense: on a cloud session, which keeps going while the phone is
 * locked. Allowed, this phone registers at once. Nothing while Gateway sends no push to phones (`PHONE_PUSH`).
 */
export function usePushAsk() {
  const { artifacts } = useAuth();
  const asked = useStored<boolean>("choice", "push-asked");
  useEffect(() => {
    if (!PHONE_PUSH || !artifacts || asked.load()) return;
    asked.save(true);
    void askForPush(artifacts);
  }, [artifacts, asked]);
}

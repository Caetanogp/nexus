import { Stack } from "expo-router";
import { Platform, useColorScheme } from "react-native";
import { useReducedMotion } from "react-native-reanimated";
import { useAuth } from "@/auth";
import { isSettingsSheet } from "@/settings-sheet";
import { useTheme } from "@/theme";
import { useGatewayDevice } from "@/code-reader";
import { useComputerLinksOwner } from "@/use-computer-links";
import { useShareInboxPrompt } from "@/use-share-inbox";
import { useSystemActions } from "@/use-system-actions";
import { usePush } from "@/use-push";
import { useRemoteControlConsent } from "@/use-remote-control-consent";
import { useColourThemeSync } from "@/use-colour-theme-sync";
import { useDeviceNotices } from "@/use-device-notices";

export const unstable_settings = { anchor: "(drawer)" };

/**
 * Pages slide in full screen over the current chat or open sidebar, as Claude's and ChatGPT's do, and Back returns to
 * that exact context. Not a page sheet: in one, a page's own sheets, its keyboard and its full-height content (a page,
 * Search) had a card's height and a second modal level to fight. Settings is the exception on iPhone: its lists fit a
 * sheet, so it opens as one (`settings-sheet.ts`). What was shared to Nexus
 * from another app opens its review (`(main)/shared`) when the app comes to the front. Siri, Shortcuts and the iOS
 * controls open a new chat, or the camera in one, after sign-in (`use-system-actions.ts`). When Gateway vouches for the
 * person's devices, this phone registers its key here, right after sign-in. Push registers here too, and a tap on
 * a push lands on its session (`use-push.ts`). The phone sends no presence heartbeat: a computer sees it online while
 * their device link is open (`computer-links.ts`); the links close on sign-out and on an organization switch. The
 * account's colour theme is read here too, while the phone syncs it (`use-colour-theme-sync.ts`). A new device or an
 * admin's reset of the person's devices shows here as an alert (`use-device-notices.ts`).
 */
export default function AppLayout() {
  const theme = useTheme();
  const dark = useColorScheme() === "dark";
  const reduceMotion = useReducedMotion();
  useShareInboxPrompt();
  useSystemActions();
  useGatewayDevice(useAuth().core);
  useComputerLinksOwner();
  useRemoteControlConsent();
  usePush();
  useDeviceNotices();
  useColourThemeSync();
  return (
    <Stack screenOptions={{ statusBarStyle: dark ? "light" : "dark", headerShown: false, contentStyle: { backgroundColor: theme.screen } }}>
      <Stack.Screen name="(drawer)" />
      <Stack.Screen
        name="(main)"
        options={({ route }) => ({
          // Settings is a page sheet on iPhone (`settings-sheet.ts`): the system's spring, the chat scaled back under it.
          presentation: route.key && isSettingsSheet(route.key, Platform.OS) ? "pageSheet" : "card",
          animation: reduceMotion ? "fade" : "default",
          gestureEnabled: true,
        })}
      />
    </Stack>
  );
}

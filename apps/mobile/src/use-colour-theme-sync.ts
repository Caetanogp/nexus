import { useEffect } from "react";
import { AppState } from "react-native";
import { useAuth } from "./auth";
import { COLOUR_THEMES, readAccount, useColourThemeState } from "./colour-theme-store";

/**
 * Reads the account's colour theme after sign-in and each time the app comes back to the front, while this phone
 * syncs it. A failed read keeps what the phone wears.
 */
export function useColourThemeSync() {
  const { core } = useAuth();
  const { sync } = useColourThemeState();
  useEffect(() => {
    if (!COLOUR_THEMES || !core || !sync) return;
    const read = () => void readAccount(core).catch(() => undefined);
    read();
    const subscription = AppState.addEventListener("change", (status) => {
      if (status === "active") read();
    });
    return () => subscription.remove();
  }, [core, sync]);
}

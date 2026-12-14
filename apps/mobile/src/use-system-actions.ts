import { router, type Href } from "expo-router";
import { useCallback, useEffect, useRef } from "react";
import { AppState } from "react-native";
import { useAuth } from "./auth";
import { handOff } from "./share-handoff";
import { shareInbox, shareInboxAvailable } from "./share-inbox-native";
import { actionOf } from "./system-actions";

const NEW_CHAT: Href = { pathname: "/session/[id]", params: { id: "new" } };

/**
 * Does the action Siri, Shortcuts or a control left (`system-actions.ts`) once someone is signed in: a new chat, and
 * for Analyze Photo the camera in it. The composer asks for the camera and says when it may not use it. An action left
 * while no one was signed in waits for the sign-in. The app looks when it opens, when it comes to the front, and when
 * an action runs while it is open.
 */
export function useSystemActions() {
  const { core, org } = useAuth();
  const taking = useRef(false);
  // A look asked for while one runs: the action can land just after that one read the file.
  const again = useRef(false);

  const take = useCallback(async () => {
    if (!shareInboxAvailable || !core || !org) return;
    if (taking.current) {
      again.current = true;
      return;
    }
    taking.current = true;
    try {
      do {
        again.current = false;
        const action = actionOf(await shareInbox.takeRequest(), Date.now());
        if (!action) continue;
        if (action === "photo") handOff({ to: "chat", org, text: "", images: [], camera: true });
        router.dismissTo(NEW_CHAT);
      } while (again.current);
    } finally {
      taking.current = false;
    }
  }, [core, org]);

  useEffect(() => {
    // Watch first, then look: an action that lands between the two still wakes the app.
    const unwatch = shareInbox.watchIntake(() => void take());
    void take();
    const subscription = AppState.addEventListener("change", (state) => {
      if (state === "active") void take();
    });
    return () => {
      unwatch();
      subscription.remove();
    };
  }, [take]);
}

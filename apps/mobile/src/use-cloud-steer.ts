import type { CoreClient } from "@nexus/kit";
import { useEffect, useMemo } from "react";
import { AppState } from "react-native";
import { openCloudSocket } from "./cloud-socket";
import { CloudSteer } from "./cloud-steer";

export const createCloudSteer = (core: CoreClient) => new CloudSteer(core, openCloudSocket);

/**
 * The screen's steering (`cloud-steer.ts`), one for each session and sign-in. Its stream to the machine closes when the
 * screen goes, and when the app leaves the front; the next action opens it again.
 */
export function useCloudSteer(core: CoreClient, key: string): CloudSteer {
  const steer = useMemo(() => createCloudSteer(core), [core, key]);
  useEffect(() => {
    const background = AppState.addEventListener("change", (state) => { if (state !== "active") steer.close(); });
    return () => { background.remove(); steer.dispose(); };
  }, [steer]);
  return steer;
}

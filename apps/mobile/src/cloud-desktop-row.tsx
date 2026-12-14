import type { CloudMachine } from "@nexus/kit";
import { useEffect, useRef, useState } from "react";
import { Text } from "react-native";
import { haptic } from "@/haptics";
import { Busy, Row } from "@/list";
import { cloudDesktopLink, desktopWatchError, MACHINE_GONE, machineGone, machineNeedsWake } from "@/session-preview";
import { text, useTheme } from "@/theme";
import { openWeb } from "@/web-links";

type Opening = { kind: "idle" } | { kind: "opening" } | { kind: "failed"; message: string };

export function CloudDesktopRow({ core, machine, onWatch }: {
  core: Parameters<typeof cloudDesktopLink>[0];
  machine: Pick<CloudMachine, "id" | "state">;
  onWatch: () => void;
}) {
  const theme = useTheme();
  const [opening, setOpening] = useState<Opening>({ kind: "idle" });
  const active = useRef(false);
  const inFlight = useRef(false);
  useEffect(() => {
    active.current = true;
    return () => { active.current = false; };
  }, []);

  const gone = machineGone(machine.state);
  const busy = opening.kind === "opening";
  const problem = gone ? MACHINE_GONE : opening.kind === "failed" ? opening.message : undefined;
  const watch = async () => {
    if (inFlight.current || gone) return;
    inFlight.current = true;
    onWatch();
    haptic("tap");
    setOpening({ kind: "opening" });
    try {
      const url = await cloudDesktopLink(core, machine.id);
      if (!active.current) return;
      if (!await openWeb(url, { inApp: true })) throw new Error("The desktop didn't open.");
      if (active.current) setOpening({ kind: "idle" });
    } catch (error) {
      if (active.current) {
        haptic("error");
        setOpening({ kind: "failed", message: desktopWatchError(error) });
      }
    } finally {
      inFlight.current = false;
    }
  };
  return <>
    {!gone ? <Row
      label={busy ? "Opening desktop…" : machineNeedsWake(machine.state) ? "Wake and watch desktop" : "Watch desktop"}
      disabled={busy} accessory={busy ? <Busy /> : undefined} accessibilityState={{ busy }}
      onPress={() => void watch()}
    /> : null}
    {problem ? <Text style={[text.sm, { color: theme.danger }]} accessibilityRole="alert">{problem}</Text> : null}
  </>;
}

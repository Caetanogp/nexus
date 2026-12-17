import { routeOf, type AgentAccessResponse, type ProviderKeySummary, type SessionPayer } from "@nexus/kit";
import type { CloudSessionAgent } from "@nexus/kit/cloud-session-helpers";
import { useEffect, useState } from "react";
import { Keyboard } from "react-native";
import { useCore } from "@/auth";
import { cloudPayers } from "@/cloud-session-start";
import { haptic } from "@/haptics";
import { Row } from "@/list";
import { Sheet, SheetTitle } from "@/sheet";

const LABELS: Record<SessionPayer, string> = { nexus: "Organization", plan: "Your Claude plan", key: "Your API key" };

export function useCloudPayer(enabled: boolean, agent: CloudSessionAgent | null) {
  const core = useCore();
  const [access, setAccess] = useState<AgentAccessResponse | null>();
  const [checked, setChecked] = useState<{ provider: string; key?: ProviderKeySummary }>();
  const [picked, setPicked] = useState<Partial<Record<CloudSessionAgent, SessionPayer>>>({});
  const entry = access?.agents?.find((item) => item.agent === agent);
  const provider = entry && routeOf(entry, "gateway")?.provider;

  useEffect(() => {
    if (!enabled) return;
    let current = true;
    void core.agentAccess().then(
      (answer) => { if (current) setAccess(answer); },
      () => { if (current) setAccess(null); },
    );
    return () => { current = false; };
  }, [core, enabled]);

  useEffect(() => {
    if (!enabled || !provider) return;
    let current = true;
    void core.providerKey(provider, { user: "me" }).then(
      (key) => { if (current) setChecked({ provider, key }); },
      () => { if (current) setChecked({ provider }); },
    );
    return () => { current = false; };
  }, [core, enabled, provider]);

  const loading = access === undefined || (provider !== undefined && checked?.provider !== provider);
  const pay = agent && !loading ? cloudPayers({
    agent, entry, subscriptions: access?.agentSubscriptions === true,
    personalKey: checked?.provider === provider ? checked?.key : undefined,
    picked: picked[agent],
  }) : undefined;
  return {
    loading,
    choices: pay?.choices ?? [],
    payer: pay?.payer,
    /** The person's payer that is no longer offered. Nothing is chosen in its place until they pick again. */
    unavailable: pay?.unavailable,
    select: (payer: SessionPayer) => { if (agent) setPicked((held) => ({ ...held, [agent]: payer })); },
  };
}

export function CloudPayerRow({ pay, disabled }: { pay: ReturnType<typeof useCloudPayer>; disabled: boolean }) {
  const [open, setOpen] = useState(false);
  const { choices, payer, unavailable, select } = pay;
  // A lost payer keeps the row, even with one choice left, so the person picks who pays instead of Nexus picking.
  if (!choices.length || (choices.length < 2 && !unavailable) || (!payer && !unavailable)) return null;
  return <>
    <Row label="Paid by" value={payer ? LABELS[payer] : `${LABELS[unavailable!]} (unavailable)`} disabled={disabled} chevron
      accessibilityState={{ expanded: open }} onPress={() => { haptic("tap"); Keyboard.dismiss(); setOpen(true); }} />
    <Sheet visible={open} onClose={() => setOpen(false)} solid>
      <SheetTitle>Paid by</SheetTitle>
      {choices.map((choice) => <Row key={choice} label={LABELS[choice]} selected={choice === payer}
        accessibilityRole="radio" accessibilityState={{ checked: choice === payer }}
        onPress={() => {
          haptic("selection");
          select(choice);
          setOpen(false);
        }} />)}
    </Sheet>
  </>;
}

import { useRef, useState } from "react";
import { Platform } from "react-native";
import { useCore } from "@/auth";
import { cloudEnd } from "@/cloud-end";
import { cloudEndTarget, cloudPinId, cloudRowActionKeys, endCloudRows, type CloudRowActionKey } from "@/cloud-row-actions";
import { CloudEndWarning, CloudSleepHeld, type CloudEndWarningStep, type EndAction } from "@/cloud-session-menu";
import { cloudError, type CloudListRow } from "@/cloud-sessions";
import { forgetCloudRow, useCloud } from "@/cloud-store";
import { haptic } from "@/haptics";
import { RenameStep } from "@/rename-step";
import type { RowAction } from "@/row-menu";
import { Sheet } from "@/sheet";
import type { SwipeAction } from "@/swipe-actions";
import { useToast } from "@/toast";
import { createCloudSteer } from "@/use-cloud-steer";

/** A step that opens a sheet waits for the long-press menu to close: iOS's context menu, Android's sheet. */
const AFTER_ROW_MENU_MS = Platform.OS === "ios" ? 400 : 250;

type Pins = { keys: readonly string[]; set: (source: "cloud", id: string, pinned: boolean) => boolean };
type Warning = { step: CloudEndWarningStep; rows: CloudListRow[]; title: string; tree: boolean };
type SwipeColors = Record<"pin" | "archive", Pick<SwipeAction, "color" | "ink">>;

/**
 * A cloud session row's long-press menu and swipe, the same in Recents (`chats.tsx`) and the drawer
 * (`drawer-sessions.tsx`): Pin, Rename, Put to sleep, Archive, Archive with subsessions and Delete
 * (`cloud-row-actions.ts` says which a row gets). Put to sleep, Archive and Delete go through `cloud-end.ts`, with the
 * session screen's sheets when work holds the machine or unpushed work may be lost; an ended row leaves every list at
 * once. Render `sheets` once.
 */
export function useCloudRowActions(pins: Pins) {
  const core = useCore();
  const toast = useToast();
  const { refresh } = useCloud(core, false);
  const [warning, setWarning] = useState<Warning | null>(null);
  const [renaming, setRenaming] = useState<{ row: CloudListRow; title: string } | null>(null);
  const [held, setHeld] = useState<{ row: CloudListRow; why: string } | null>(null);
  const ending = useRef(false);
  const flow = cloudEnd(core);
  const later = (step: () => void) => setTimeout(step, AFTER_ROW_MENU_MS);
  const failed = (error: unknown) => toast({ text: cloudError(error, "session"), haptic: "error" });

  const end = (action: EndAction, rows: CloudListRow[], force: boolean, title: string, tree: boolean) => {
    if (ending.current || !rows.length) return;
    ending.current = true;
    void endCloudRows(flow.end, rows, force).then(({ ended, held, worktrees, error }) => {
      for (const row of ended) {
        forgetCloudRow(core, row.key, row.sessionId);
        pins.set("cloud", cloudPinId(row), false);
      }
      if (error) return failed(error);
      if (held.length) {
        const step = { kind: "warning" as const, action, machineId: held[0]!.machineId!, worktrees };
        return later(() => setWarning({ step, rows: held, title, tree }));
      }
      const done = action === "archive" ? "Archived" : "Deleted";
      toast({ text: tree ? `${done} “${title}” and its subsessions` : `${done} “${title}”`, haptic: "success" });
    }).finally(() => { ending.current = false; });
  };

  const sleep = (row: CloudListRow, force: boolean) => {
    const target = cloudEndTarget(row);
    if (!target) return;
    // A stream of its own, as Rename's: the host reserves its machine before Gateway puts it to sleep.
    const steer = createCloudSteer(core);
    void cloudEnd(core, undefined, (machineId) => steer.reserveSleep(machineId)).sleep(target, { force }).then((slept) => {
      if (slept.kind === "held") return later(() => setHeld({ row, why: slept.why }));
      refresh();
      toast({ text: `Put “${row.title}” to sleep`, haptic: "success" });
    }, failed).finally(() => steer.dispose());
  };

  const rename = () => {
    const title = renaming?.title.trim();
    if (!renaming || !title) return;
    const { row } = renaming;
    setRenaming(null);
    // A stream of its own: a steer holds one machine's stream, and each row is on its own machine.
    const steer = createCloudSteer(core);
    void steer.rename(row, title).then(() => {
      refresh();
      toast({ text: `Renamed “${title}”`, haptic: "success" });
    }, failed).finally(() => steer.dispose());
  };

  const pinned = (row: CloudListRow) => pins.keys.includes(row.key);
  const togglePin = (row: CloudListRow) => {
    haptic("selection");
    pins.set("cloud", cloudPinId(row), !pinned(row));
  };

  const action = (key: CloudRowActionKey, row: CloudListRow, children: readonly CloudListRow[]): RowAction => {
    switch (key) {
      case "pin": return {
        key, label: pinned(row) ? "Unpin" : "Pin", icon: { ios: pinned(row) ? "pin.slash" : "pin", android: "push_pin" }, onPress: () => togglePin(row),
      };
      case "rename": return {
        key, label: "Rename", icon: { ios: "pencil", android: "edit" }, onPress: () => later(() => setRenaming({ row, title: row.title })),
      };
      case "sleep": return { key, label: "Put to sleep", icon: { ios: "moon.zzz", android: "bedtime" }, onPress: () => sleep(row, false) };
      case "archive": return {
        key, label: "Archive", icon: { ios: "archivebox", android: "archive" }, onPress: () => end("archive", [row], false, row.title, false),
      };
      case "archive-all": return {
        key, label: "Archive with subsessions", icon: { ios: "archivebox", android: "archive" },
        onPress: () => end("archive", [row, ...children], false, row.title, true),
      };
      case "delete": return {
        key, label: "Delete", icon: { ios: "trash", android: "delete" }, destructive: true, onPress: () => end("delete", [row], false, row.title, false),
      };
    }
  };

  /** The row's long-press menu, and its VoiceOver actions. `children` are the subsessions shown under a root. */
  const actions = (row: CloudListRow, children: readonly CloudListRow[] = []): RowAction[] =>
    cloudRowActionKeys(row, children.length).map((key) => action(key, row, children));

  /** The row's swipe: Pin, and Archive when the row has a machine to end. */
  const swipe = (row: CloudListRow, colors: SwipeColors): SwipeAction[] => actions(row).flatMap((item): SwipeAction[] => {
    if (item.key === "pin") return [{ ...item, icon: "pin", ...colors.pin }];
    if (item.key === "archive") return [{ ...item, icon: "archive", ...colors.archive }];
    return [];
  });

  const sheets = <>
    <Sheet visible={warning !== null} onClose={() => setWarning(null)}>
      {warning ? <CloudEndWarning step={warning.step} onClose={() => setWarning(null)} onEnd={(action, force) => {
        setWarning(null);
        if (force && action === warning.step.action) end(action, warning.rows, true, warning.title, warning.tree);
      }} /> : null}
    </Sheet>
    <Sheet visible={held !== null} onClose={() => setHeld(null)}>
      {held ? <CloudSleepHeld why={held.why} onClose={() => setHeld(null)} onSleep={() => {
        setHeld(null);
        sleep(held.row, true);
      }} /> : null}
    </Sheet>
    <Sheet visible={renaming !== null} onClose={() => setRenaming(null)}>
      <RenameStep value={renaming?.title ?? ""} onChange={(title) => setRenaming((current) => current && { ...current, title })}
        onSave={rename} onCancel={() => setRenaming(null)} label="Session title" />
    </Sheet>
  </>;

  return { actions, swipe, sheets };
}

import { useEffect, useMemo, useState } from "react";
import { FlatList, Keyboard, useWindowDimensions } from "react-native";
import { useAuth, useStored } from "@/auth";
import { cloudProjectChoices, type CloudProject } from "@/cloud-session-start";
import { haptic } from "@/haptics";
import { Footnote, Loading, Row } from "@/list";
import { Sheet, SheetRow, SheetTitle } from "@/sheet";

type ProjectList =
  | { kind: "loading" }
  | { kind: "unavailable" }
  | { kind: "failed" }
  | { kind: "loaded"; choices: CloudProject[] };

export function useCloudProjectPicker(enabled: boolean) {
  const { agent } = useAuth();
  const stored = useStored<string>("choice", "cloud-project");
  const saved = useMemo(() => stored.load(), [stored]);
  const [picked, setPicked] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const [list, setList] = useState<ProjectList>({ kind: "loading" });

  useEffect(() => {
    if (!enabled || !agent) return;
    const controller = new AbortController();
    const failed = () => { if (!controller.signal.aborted) setList({ kind: "failed" }); };
    void agent.projects(controller.signal).then((result) => {
      if (controller.signal.aborted) return;
      if (result.kind === "failed" || (result.kind === "list" && result.list.gateway === "unavailable")) {
        failed();
        return;
      }
      const choices = result.kind === "list" && result.list.gateway === "on" ? cloudProjectChoices(result.list.projects) : [];
      setList({ kind: "loaded", choices });
    }, failed);
    return () => controller.abort();
  }, [agent, attempt, enabled]);

  const visible: ProjectList = agent ? list : { kind: "unavailable" };
  const id = picked ?? saved;
  return {
    list: visible,
    selected: visible.kind === "loaded" ? visible.choices.find((project) => project.id === id) : undefined,
    select: (project: CloudProject) => { setPicked(project.id); stored.save(project.id); },
    retry: () => {
      setList({ kind: "loading" });
      setAttempt((count) => count + 1);
    },
  };
}

export function CloudProjectPickerRow({ picker, disabled }: {
  picker: ReturnType<typeof useCloudProjectPicker>;
  disabled: boolean;
}) {
  const { height } = useWindowDimensions();
  const [open, setOpen] = useState(false);
  const { list, selected, select, retry } = picker;
  const empty = list.kind === "loaded" && list.choices.length === 0;
  return <>
    <Row label="Project" detail={selected?.name ?? "Choose a project"} disabled={disabled} chevron
      accessibilityState={{ expanded: open }} onPress={() => { haptic("tap"); Keyboard.dismiss(); setOpen(true); }} />
    <Sheet visible={open} onClose={() => setOpen(false)} solid>
      <SheetTitle>Choose a project</SheetTitle>
      {list.kind === "loading" ? <Loading bare rows={2} /> : null}
      {list.kind === "unavailable" ? <Footnote>Projects are unavailable in this app.</Footnote> : null}
      {list.kind === "failed" ? <Footnote tone="danger">Could not load projects.</Footnote> : null}
      {empty ? <Footnote>No projects are available for Cloud sessions.</Footnote> : null}
      {list.kind === "failed" || empty ? <SheetRow label="Retry" onPress={() => { haptic("tap"); retry(); }} /> : null}
      {list.kind === "loaded" && !empty ? <FlatList
        data={list.choices} style={{ maxHeight: height * 0.5 }} keyExtractor={(project) => project.id}
        renderItem={({ item }) => <Row label={item.name} selected={item.id === selected?.id} onPress={() => {
          haptic("selection");
          select(item);
          setOpen(false);
        }} />}
      /> : null}
    </Sheet>
  </>;
}

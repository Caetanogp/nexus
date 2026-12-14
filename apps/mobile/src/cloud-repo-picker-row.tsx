import type { LinkedRepositorySummary } from "@nexus/kit";
import { useEffect, useMemo, useState } from "react";
import { FlatList, Keyboard, useWindowDimensions } from "react-native";
import { useCore } from "@/auth";
import { cloudRepoChoices } from "@/cloud-repo-picker";
import { cloudError } from "@/cloud-sessions";
import { haptic } from "@/haptics";
import { Field, Footnote, Loading, Row } from "@/list";
import { Sheet, SheetRow } from "@/sheet";

type RepositoryList =
  | { kind: "loading" }
  | { kind: "error"; message: string }
  | { kind: "loaded"; repositories: LinkedRepositorySummary[] };

export function CloudRepoPickerRow({ selected, recents, disabled, onPick, onType }: {
  selected?: string;
  recents: readonly string[];
  disabled: boolean;
  onPick: (fullName: string) => void;
  onType: () => void;
}) {
  const core = useCore();
  const { height } = useWindowDimensions();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [attempt, setAttempt] = useState(0);
  const [list, setList] = useState<RepositoryList>({ kind: "loading" });

  useEffect(() => {
    if (!open) return;
    let current = true;
    void core.repositories().then(
      ({ repositories }) => { if (current) setList({ kind: "loaded", repositories }); },
      (error: unknown) => { if (current) setList({ kind: "error", message: cloudError(error) }); },
    );
    return () => { current = false; };
  }, [attempt, core, open]);

  const choices = useMemo(
    () => list.kind === "loaded" ? cloudRepoChoices(list.repositories, recents, query) : [],
    [list, recents, query],
  );
  const empty = list.kind === "loaded" && list.repositories.length === 0;
  const close = () => {
    Keyboard.dismiss();
    setOpen(false);
  };

  return <>
    <Row label="Repository" detail={selected || "Choose a repository"} disabled={disabled} chevron
      accessibilityState={{ expanded: open }}
      onPress={() => {
        haptic("tap");
        Keyboard.dismiss();
        setQuery("");
        setList({ kind: "loading" });
        setOpen(true);
      }} />
    <Sheet visible={open} onClose={close} solid>
      <Field value={query} onChangeText={setQuery} placeholder="Search repositories" accessibilityLabel="Search repositories"
        autoCapitalize="none" autoCorrect={false} returnKeyType="search" />
      {list.kind === "loading" ? <Loading bare rows={2} /> : null}
      {list.kind === "error" ? <Footnote tone="danger">{list.message}</Footnote> : null}
      {empty ? <Footnote>The Nexus GitHub App can't see any repositories in this organization.</Footnote> : null}
      {empty || list.kind === "error" ? <SheetRow label="Retry" onPress={() => {
        haptic("tap");
        setList({ kind: "loading" });
        setAttempt((n) => n + 1);
      }} /> : null}
      {list.kind === "loaded" && !empty && choices.length === 0 ? <Footnote>No matching repositories.</Footnote> : null}
      {choices.length ? <FlatList
        style={{ maxHeight: height * 0.5 }}
        data={choices}
        keyExtractor={(repo) => repo.fullName}
        keyboardShouldPersistTaps="handled"
        renderItem={({ item }) => (
          <Row label={item.fullName} monoLabel detail={item.private ? "Private" : undefined}
            selected={selected?.toLowerCase() === item.fullName.toLowerCase()}
            onPress={() => {
              haptic("selection");
              onPick(item.fullName);
              close();
            }} />
        )}
      /> : null}
      <SheetRow label="Type a repository" onPress={() => {
        haptic("tap");
        onType();
        close();
      }} />
    </Sheet>
  </>;
}

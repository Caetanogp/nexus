import { useEffect, useRef, type ComponentRef } from "react";
import { ScrollView, StyleSheet, Text, useWindowDimensions } from "react-native";
import { taskDuration, taskStatus } from "./cloud-tasks";
import { duration } from "./code-timeline";
import { Footnote, Row } from "./list";
import { Sheet, SheetRow, SheetTitle } from "./sheet";
import { mono, useTheme } from "./theme";
import type { useCloudTasks } from "./use-cloud-tasks";

export function CloudTaskSheet({ tasks, open, selected, output, listError, outputError, stopping, show, close, stop }: ReturnType<typeof useCloudTasks>) {
  const theme = useTheme();
  const { height } = useWindowDimensions();
  const scroll = useRef<ComponentRef<typeof ScrollView>>(null);
  const running = selected?.status === "running";
  const outputText = output?.output;
  useEffect(() => {
    if (running && outputText) scroll.current?.scrollToEnd({ animated: false });
  }, [running, outputText]);
  const now = Date.now();
  return <Sheet visible={open} onClose={close}>
    {selected ? <>
      <SheetRow label="Back to tasks" onPress={() => show({ kind: "list" })} />
      <SheetTitle>{selected.command}</SheetTitle>
      <Footnote>{taskStatus(selected)} · {duration(taskDuration(selected, now))}</Footnote>
      {outputError ? <Footnote tone="danger">{outputError}</Footnote> : null}
      {output?.truncated ? <Footnote>Earlier output is unavailable.</Footnote> : null}
      {output?.output ? <ScrollView key={selected.id} ref={scroll} style={[styles.output, { maxHeight: height * 0.42, backgroundColor: theme.grouped }]}
        onContentSizeChange={selected.status === "running" ? () => scroll.current?.scrollToEnd({ animated: false }) : undefined}>
        <Text selectable style={[styles.code, { color: theme.foreground }]}>{output.output}</Text>
      </ScrollView> : !outputError ? <Footnote>{selected.status === "running"
        ? output ? "No output yet." : "Loading output…"
        : "No output is available for this task."}</Footnote> : null}
      {selected.status === "running" ? stopping
        ? <Footnote>Stopping task…</Footnote>
        : <SheetRow label="Stop task" tone="danger" onPress={() => void stop()} /> : null}
    </> : <>
      <SheetTitle>Tasks</SheetTitle>
      {listError ? <Footnote tone="danger">{listError}</Footnote> : null}
      {tasks.length ? <ScrollView style={{ maxHeight: height * 0.57 }}>
        {tasks.map((task) => <Row key={task.id} label={task.command} monoLabel chevron
          detail={`${taskStatus(task)} · ${duration(taskDuration(task, now))}`}
          onPress={() => show({ kind: "output", id: task.id })} />)}
      </ScrollView> : <Footnote>No background tasks.</Footnote>}
    </>}
    <SheetRow label="Close" onPress={close} />
  </Sheet>;
}

const styles = StyleSheet.create({
  output: { marginHorizontal: 16, borderRadius: 10 },
  code: { fontFamily: mono, fontSize: 13, lineHeight: 19, padding: 12 },
});

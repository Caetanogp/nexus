import type { DiffFile } from "@nexus/kit/unified-diff";
import { ScrollView, StyleSheet, Text, View } from "react-native";
import { codeBlockText } from "@/code-block-style";
import { useTheme } from "@/theme";

export function CloudFileDiff({ file }: { file: DiffFile }) {
  const theme = useTheme();
  return (
    <ScrollView horizontal nestedScrollEnabled style={[styles.code, { backgroundColor: theme.userBubble }]} contentContainerStyle={styles.content}>
      <View>
        {file.hunks.length ? file.hunks.map((hunk, index) => (
          <Text key={index} selectable style={[codeBlockText, { color: theme.foreground }]}>
            <Text style={{ color: theme.muted }}>{hunk.header}{"\n"}</Text>
            {hunk.lines.map(({ kind, text }, line) => (
              <Text key={line} style={kind === "add" ? { backgroundColor: theme.fill } : kind === "remove" ? { color: theme.danger } : undefined}>
                {text}{line < hunk.lines.length - 1 ? "\n" : ""}
              </Text>
            ))}
          </Text>
        )) : (
          <Text selectable style={[codeBlockText, { color: theme.muted }]}>{file.headers.join("\n") || "No line changes."}</Text>
        )}
      </View>
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  code: { marginHorizontal: 12, marginBottom: 12, borderRadius: 12 },
  content: { padding: 12 },
});

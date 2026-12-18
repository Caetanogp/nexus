import { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useAuth } from "./auth";
import { BUILT_INS, NEXUS, nameOf, themeOf, type ColourTheme } from "./colour-theme";
import { pickColourTheme, setColourThemeSync, useColourThemeState, type Picked } from "./colour-theme-store";
import { Row, Section } from "./list";
import { Switch } from "./switch";
import { useTheme } from "./theme";

/** What the phone says after a pick that did not reach the account. */
const NOTES: Partial<Record<Picked, string>> = {
  stale: "Changed on another device. Nexus now shows the theme your account has.",
  failed: "Worn on this phone, but not saved to your account. It is tried again when you pick a theme.",
};

/** Two squares of a theme: its page and its primary colour, in the mode it has (dark first). */
function Swatch({ theme, page, primary }: { theme: ColourTheme | undefined; page: string; primary: string }) {
  const colours = theme?.dark ?? theme?.light;
  return (
    <View style={styles.swatch} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <View style={[styles.half, { backgroundColor: colours?.["nx-bg"] ?? page }]} />
      <View style={[styles.half, { backgroundColor: colours?.["nx-primary"] ?? primary }]} />
    </View>
  );
}

/**
 * Settings › Preferences' colour themes: Nexus, the built-ins and the account's imported themes, and whether this phone
 * follows the account's choice. A theme that does not check out is not listed.
 */
export function ColourThemeSection() {
  const theme = useTheme();
  const { core } = useAuth();
  const { choice, sync } = useColourThemeState();
  const [note, setNote] = useState<string>();
  const imported = choice.imported.flatMap((entry) => {
    const worn = themeOf(entry.id, choice.imported);
    return worn ? [{ id: entry.id, name: nameOf(entry), theme: worn }] : [];
  });
  const options = [{ id: NEXUS, name: "Nexus", theme: undefined as ColourTheme | undefined }, ...BUILT_INS, ...imported];
  const pick = (id: string) => {
    setNote(undefined);
    void pickColourTheme(id, core).then((picked) => setNote(NOTES[picked]));
  };
  const footer = note ?? (sync
    ? "Your account keeps the theme, so it follows you to Nexus UI and the desktop app."
    : "This phone keeps its own theme. Nexus UI and the desktop app keep theirs.");
  return (
    <Section title="Colour theme" footer={footer}>
      {options.map((option) => (
        <Row
          key={option.id}
          label={option.name}
          leading={<Swatch theme={option.theme} page={theme.screen} primary={theme.primary} />}
          selected={choice.selected === option.id}
          onPress={() => pick(option.id)}
        />
      ))}
      <Row
        label="Sync theme across devices"
        accessory={
          <Switch
            value={sync}
            accessibilityLabel="Sync theme across devices"
            onValueChange={(on) => {
              setNote(undefined);
              void setColourThemeSync(on, core).catch(() => undefined);
            }}
          />
        }
      />
    </Section>
  );
}

const styles = StyleSheet.create({
  swatch: { width: 28, height: 28, borderRadius: 8, overflow: "hidden", flexDirection: "row" },
  half: { flex: 1 },
});

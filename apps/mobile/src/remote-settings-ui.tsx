import type { ComputerEffort, ComputerModelChoice, ComputerRouteChoices } from "@nexus/kit/computer-types";
import type { ReactNode } from "react";
import { Keyboard, Pressable, StyleSheet, Text, View } from "react-native";
import { haptic } from "./haptics";
import { Icon, type IconName } from "./icon";
import { PressScale } from "./press-scale";
import { ripple } from "./press";
import { ProviderMark } from "./provider-mark";
import { font, text, useTheme } from "./theme";
import { ComposerPicker, composerControls } from "./composer-controls";
import { CHROME_FONT_SCALE } from "./text-size";

/** Labels stay readable in sheets; the compact composer always keeps a 44 pt touch target. */
/** A composer chip. `asks` draws it in the text colour: a choice still to make before sending. */
export function SettingsChip({ label, value, displayValue = value, leading, asks, disabled, onPress }: { label: string; value: string; displayValue?: string; leading?: React.ReactNode; asks?: boolean; disabled?: boolean; onPress: () => void }) {
  const theme = useTheme();
  return <ComposerPicker onPress={() => { Keyboard.dismiss(); haptic("selection"); onPress(); }} disabled={disabled} label={`${label}: ${value}`} style={styles.chip}>
    {leading}<Text numberOfLines={1} maxFontSizeMultiplier={CHROME_FONT_SCALE} style={[composerControls.pickerText, { color: asks ? theme.foreground : theme.muted }]}>{displayValue}</Text><Icon name="chevron" size={12} color={theme.muted} />
  </ComposerPicker>;
}

/**
 * One row of a remote-control menu, inset in its sheet with rounded corners, as iOS's menus draw a row.
 * - `icon` (or `leading`, such as a provider's mark) sits in a tile; `bare` drops the tile, for a back row.
 * - `dot` is a status colour on the tile's corner: the only hue in the menu.
 * - `selected` makes it a radio choice: a check, and the row's quiet fill. `opens` marks a row that shows another
 *   step of the same sheet, with a forward chevron.
 * A row highlights under the finger (`press.ts`); it does not shrink, as a button does.
 */
export function RemoteChoice({ label, detail, selected, disabled, opens, icon, leading, bare, dot, onPress }: { label: string; detail?: string | null; selected?: boolean; disabled?: boolean; opens?: boolean; icon?: IconName; leading?: ReactNode; bare?: boolean; dot?: string; onPress: () => void }) {
  const theme = useTheme();
  const mark = leading ?? (icon ? <Icon name={icon} size={bare ? 18 : 17} color={bare ? theme.muted : theme.foreground} /> : null);
  return <Pressable android_ripple={ripple(theme)} onPress={() => { haptic("selection"); onPress(); }} disabled={disabled} accessibilityRole={selected === undefined ? "button" : "radio"} accessibilityLabel={[label, detail].filter(Boolean).join(". ")} accessibilityState={{ checked: selected, disabled }}
    style={({ pressed }) => [styles.choice, { backgroundColor: pressed ? theme.glassChosen : selected ? theme.glassFill : "transparent" }]}>
    {mark ? <View style={[styles.tile, bare ? styles.bare : { backgroundColor: theme.glassFill }, { opacity: disabled ? 0.45 : 1 }]}>{mark}{dot ? <View style={[styles.dot, { backgroundColor: dot, borderColor: theme.glassSolid }]} /> : null}</View> : null}
    <View style={[styles.words, { opacity: disabled ? 0.45 : 1 }]}>
      <Text numberOfLines={1} style={[styles.label, { color: theme.foreground }]}>{label}</Text>
      {detail ? <Text numberOfLines={2} style={[styles.detail, { color: theme.muted }]}>{detail}</Text> : null}
    </View>
    <View style={styles.end}>{selected ? <Icon name="check" size={17} color={theme.primary} /> : opens ? <Icon name="forward" size={13} color={theme.tertiary} /> : null}</View>
  </Pressable>;
}
/** A heading over a group of rows in a sheet. */
export function RemoteSection({ children }: { children: string }) {
  const theme = useTheme();
  return <Text accessibilityRole="header" style={[styles.section, { color: theme.tertiary }]}>{children}</Text>;
}
/** A hairline between groups of rows, inset as the rows are. */
export function RemoteDivider() {
  const theme = useTheme();
  return <View style={[styles.divider, { backgroundColor: theme.separator }]} />;
}
export function RemoteModels({ models, selected, disabled, onPick }: { models: readonly ComputerModelChoice[]; selected: string | null; disabled?: boolean; onPick: (model: string | null) => void }) {
  return <><RemoteChoice icon="computer" label="Computer default" detail="The model this project uses on the computer" selected={selected === null} disabled={disabled} onPress={() => onPick(null)} />
    {models.map((model) => <RemoteChoice key={model.id} leading={<ProviderMark model={model.id} size={17} />} label={model.name} detail={model.name !== model.id ? model.id : null} selected={model.id === selected} disabled={disabled} onPress={() => onPick(model.id)} />)}
    {selected !== null && !models.some((model) => model.id === selected) ? <SettingsNote icon="info">{selected} is no longer available. Choose a model or refresh the computer’s settings.</SettingsNote> : null}
  </>;
}
/** `selected` is undefined when the current level is one this phone cannot show: no choice is marked. */
export function RemoteEfforts({ efforts, selected, disabled, onPick }: { efforts: readonly ComputerEffort[]; selected: ComputerEffort | null | undefined; disabled?: boolean; onPick: (effort: ComputerEffort | null) => void }) {
  return <><RemoteChoice icon="gauge" label="Agent default" selected={selected === null} disabled={disabled} onPress={() => onPick(null)} />
    {efforts.map((effort) => <RemoteChoice key={effort} leading={<EffortMeter effort={effort} />} label={effortLabel(effort)} selected={selected === effort} disabled={disabled} onPress={() => onPick(effort)} />)}
  </>;
}
/** How much a level thinks, as four rising bars: the more filled, the deeper. Grey only: a level is not a status. */
export function EffortMeter({ effort }: { effort: ComputerEffort | null }) {
  const theme = useTheme();
  const filled = effortRank(effort);
  return <View style={styles.meter} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {[0, 1, 2, 3].map((bar) => <View key={bar} style={[styles.bar, { height: 5 + bar * 3, backgroundColor: bar < filled ? theme.foreground : theme.chartMuted }]} />)}
  </View>;
}
/** Bars a level fills, of four. */
export function effortRank(effort: ComputerEffort | null): number {
  switch (effort) {
    case null: case "none": return 0;
    case "minimal": case "low": return 1;
    case "medium": return 2;
    case "high": return 3;
    case "xhigh": case "max": case "ultra": return 4;
  }
}
/** Who pays, as an icon: your plan, your own key, or Nexus. */
export function payerIcon(payer: string | undefined): IconName {
  return payer === "plan" ? "plan" : payer === "apiKey" ? "keys" : payer === "gateway" ? "gateway" : "members";
}
export function RemoteRoutes({ routes, selected, disabled, onPick }: { routes: readonly ComputerRouteChoices[]; selected?: { via: string; payer: string }; disabled?: boolean; onPick: (route: ComputerRouteChoices) => void }) {
  return <>{routes.map((route) => <RemoteChoice key={`${route.via}:${route.payer}`} icon={payerIcon(route.payer)} label={route.label} detail={[route.detail, route.state === "unknown" ? "Availability could not be confirmed on the computer." : route.state === "unavailable" ? "Unavailable on this computer." : null].filter(Boolean).join(" ")} selected={route.via === selected?.via && route.payer === selected.payer} disabled={disabled || route.state !== "usable"} onPress={() => onPick(route)} />)}
    {!routes.length ? <SettingsNote icon="info">No payment choices were reported by this computer. Refresh its saved projects.</SettingsNote> : null}
  </>;
}
export function SettingsNote({ children, danger, icon }: { children: React.ReactNode; danger?: boolean; icon?: IconName }) {
  const theme = useTheme();
  const color = danger ? theme.danger : theme.muted;
  return <View style={styles.noteRow}>
    {icon ? <View style={styles.noteIcon}><Icon name={icon} size={15} color={color} /></View> : null}
    <Text accessibilityLiveRegion="polite" style={[styles.note, { color }]}>{children}</Text>
  </View>;
}
/** A sheet's button: a quiet filled pill that gives under the finger. */
export function SettingsAction({ label, icon, disabled, onPress }: { label: string; icon?: IconName; disabled?: boolean; onPress: () => void }) {
  const theme = useTheme();
  return <PressScale disabled={disabled} onPress={onPress} hostStyle={styles.actionHost} style={[styles.action, { backgroundColor: theme.glassFill, opacity: disabled ? 0.4 : 1 }]} accessibilityRole="button" accessibilityState={{ disabled }}>
    {icon ? <Icon name={icon} size={16} color={theme.foreground} /> : null}
    <Text style={[styles.actionLabel, { color: theme.foreground }]}>{label}</Text>
  </PressScale>;
}
export function effortLabel(effort: ComputerEffort | null) { return effort ? effort[0].toUpperCase() + effort.slice(1) : "Agent default"; }
/** The label of a level the computer runs that this phone does not know. */
export const COMPUTER_EFFORT = "Set on the computer";
const styles = StyleSheet.create({
  chip: { maxWidth: 180 },
  choice: { minHeight: 56, flexDirection: "row", alignItems: "center", marginHorizontal: 8, paddingHorizontal: 12, paddingVertical: 10, gap: 12, borderRadius: 16, borderCurve: "continuous", overflow: "hidden" },
  tile: { width: 32, height: 32, borderRadius: 9, borderCurve: "continuous", alignItems: "center", justifyContent: "center" },
  bare: { width: 24 },
  dot: { position: "absolute", right: -3, bottom: -3, width: 11, height: 11, borderRadius: 6, borderWidth: 2 },
  words: { flex: 1, gap: 2 }, label: { ...text.body, fontFamily: font.medium }, detail: { ...text.secondary, fontFamily: font.regular },
  end: { width: 20, alignItems: "center" },
  section: { ...text.xs, fontFamily: font.medium, paddingHorizontal: 20, paddingTop: 14, paddingBottom: 6 },
  divider: { height: StyleSheet.hairlineWidth, marginHorizontal: 20, marginVertical: 6 },
  meter: { flexDirection: "row", alignItems: "flex-end", gap: 2, height: 14 },
  bar: { width: 3, borderRadius: 1.5 },
  noteRow: { flexDirection: "row", gap: 8, paddingHorizontal: 20, paddingVertical: 12 },
  noteIcon: { paddingTop: 2 },
  note: { ...text.secondary, fontFamily: font.regular, flex: 1 },
  actionHost: { marginHorizontal: 16, marginVertical: 6 },
  action: { minHeight: 48, borderRadius: 14, borderCurve: "continuous", flexDirection: "row", gap: 8, alignItems: "center", justifyContent: "center", paddingHorizontal: 16 },
  actionLabel: { ...text.body, fontFamily: font.medium },
});

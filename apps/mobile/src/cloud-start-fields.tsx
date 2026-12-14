import { useMemo, useState } from "react";
import { Keyboard } from "react-native";
import { useStored } from "@/auth";
import { cloudStartSources, shownCloudStartSource, type CloudStartSource } from "@/cloud-session-start";
import { haptic } from "@/haptics";
import { Field, Row, Section } from "@/list";

/** Gateway refused a start with no repository: the choice stays hidden until the app restarts. */
let noRepoRefused = false;

export function useCloudStartSource(fromRepository: boolean) {
  const stored = useStored<CloudStartSource>("choice", "cloud-start-source");
  const [picked, setPicked] = useState<CloudStartSource>();
  const [refused, setRefused] = useState(noRepoRefused);
  const saved = useMemo(() => fromRepository ? undefined : stored.load(), [fromRepository, stored]);
  const sources = cloudStartSources(refused);
  const source = shownCloudStartSource(picked ?? saved, sources);
  const select = (next: CloudStartSource) => { setPicked(next); stored.save(next); };
  const refuseNoRepo = () => {
    noRepoRefused = true;
    setRefused(true);
    select("repository");
  };
  return { source, sources, select, refuseNoRepo };
}

export function CloudStartSourceRows({ source, sources, onSelect, disabled }: {
  source: CloudStartSource;
  sources: readonly { id: CloudStartSource; label: string }[];
  onSelect: (source: CloudStartSource) => void;
  disabled: boolean;
}) {
  return <Section title="Start from">
    {sources.map(({ id: choice, label }) => <Row key={choice} label={label}
      selected={choice === source} disabled={disabled} accessibilityRole="radio"
      accessibilityState={{ checked: choice === source }}
      onPress={() => {
        if (choice === source) return;
        Keyboard.dismiss();
        haptic("selection");
        onSelect(choice);
      }} />)}
  </Section>;
}

export function CloudTitleField({ title, onChange, disabled }: { title: string; onChange: (title: string) => void; disabled: boolean }) {
  return <Section title="Title">
    <Field value={title} onChangeText={onChange} accessibilityLabel="Title (optional)" placeholder="Optional"
      editable={!disabled} maxLength={200} />
  </Section>;
}

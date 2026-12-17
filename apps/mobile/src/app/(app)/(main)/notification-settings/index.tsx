import { NOTIFICATION_GROUPS } from "@nexus/kit";
import { Linking } from "react-native";
import { useAuth } from "@/auth";
import { channelsLine, GROUPS, PUSH_WHERE } from "@/inbox";
import { Blank, Footnote, Loading, Page, Row, Section } from "@/list";
import { Switch } from "@/switch";
import { useNotificationSettings } from "@/use-notification-settings";
import { usePhonePush } from "@/use-phone-push";

/**
 * What notifies you, and where (brand v5's P97 on the phone): the account's groups under its name, each with the
 * channels it reaches you on ("Push · Email · Inbox"), and each opening its channels (`[group].tsx`). Everything always
 * reaches the inbox. The design's "Following your default" line waits on the Gateway, which keeps one set of choices
 * per account and no default across accounts. Phone push shows only when Gateway can push to this phone.
 */
export default function NotificationSettings() {
  const { orgName } = useAuth();
  const { settings, error, pushAvailable } = useNotificationSettings();
  const phone = usePhonePush();

  if (!settings) return error ? <Blank title="Couldn't load your notifications" body={error} tone="danger" /> : <Loading alone />;
  const toggle = (label: string, value: boolean | null, key: "needsYou" | "finished") => (
    <Row
      label={label}
      accessory={<Switch value={value === true} onValueChange={(on) => phone.set({ [key]: on })} disabled={value === null || phone.saving} accessibilityLabel={label} />}
    />
  );
  return (
    <Page>
      {error ? <Footnote tone="danger">{error}</Footnote> : null}
      {phone.error ? <Footnote tone="danger">{phone.error}</Footnote> : null}
      {phone.settings ? (
        <Section title="Phone push" caps>
          {toggle("Push when a session needs you", phone.settings.needsYou, "needsYou")}
          {toggle("Push when a session finishes", phone.settings.finished, "finished")}
          {phone.blocked ? <Row label="Turn on notifications in Settings" detail="Notifications are off for Nexus on this phone." tone="primary" onPress={() => void Linking.openSettings()} /> : null}
        </Section>
      ) : null}
      <Section
        title={orgName || "This account"}
        caps
        footer={pushAvailable ? PUSH_WHERE : "This Gateway can't send push yet. Your choices are kept for when it can."}
      >
        {NOTIFICATION_GROUPS.filter((group) => settings.some((s) => s.group === group)).map((group) => (
          <Row key={group} label={GROUPS[group].label} detail={channelsLine(settings, group)} href={{ pathname: "/notification-settings/[group]", params: { group } }} />
        ))}
      </Section>
    </Page>
  );
}

import { ProviderMark } from "./provider-mark";
import { RemoteChoice, SettingsNote } from "./remote-settings-ui";
import type { CommandModel } from "./use-command-model";

/** The session's model, in the settings summary. It opens the list, or Antigravity's reason. */
export function CommandModelRow({ command, onPress }: { command: CommandModel; onPress: () => void }) {
  const name = command.choices?.kind === "pick" ? command.choices.models.find((m) => m.id === command.current)?.name : undefined;
  return <RemoteChoice leading={<ProviderMark model={command.current ?? "nexus"} size={17} />} opens label="Model"
    detail={name ?? command.current ?? "Agent default"} onPress={onPress} />;
}

/** The models to send as a command. A change shows in the session as the runner's notice. */
export function CommandModelPage({ command, onPicked }: { command: CommandModel; onPicked: () => void }) {
  const { choices } = command;
  if (!choices) return <SettingsNote icon="info">Reading this computer’s models…</SettingsNote>;
  if (choices.kind === "fixed") return <SettingsNote icon="info">{choices.reason}</SettingsNote>;
  return <>
    {command.note ? <SettingsNote icon="info">{command.note}</SettingsNote> : null}
    {choices.models.map((model) => <RemoteChoice key={model.id} leading={<ProviderMark model={model.id} size={17} />} label={model.name}
      detail={model.name !== model.id ? model.id : null} selected={model.id === command.current} disabled={!command.ready || model.id === command.current}
      onPress={() => { command.pick(model.id); onPicked(); }} />)}
    {!choices.models.length ? <SettingsNote icon="info">This computer reported no models for this agent.</SettingsNote> : null}
  </>;
}

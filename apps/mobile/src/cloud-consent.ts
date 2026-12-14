import { agreeTo, hostOf, providersFor, type Agreed, type Served } from "./ai-consent";
import { AUTO } from "./meta";
import { providerOf } from "./providers";

/**
 * App Review 5.1.2(i) for cloud sessions: the prompt, a follow-up and their files go to the provider that serves the
 * session's model. The person picks that model on the New Cloud session screen, so the question names its host alone.
 * When the model is not known (a session Gateway has not described yet, or one with no model), it names every
 * provider the person's models can reach, as the agent screen does.
 */
export function cloudProviders(model: string | null | undefined, models: Served[]): string[] {
  if (!model || model === AUTO) return providersFor(AUTO, models);
  const listed = models.find((m) => m.id === model);
  return [listed ? hostOf(listed) : providerOf(model)];
}

/**
 * Whether a cloud session may send. It shares the chat's kept consent (`keptConsent`): a provider agreed to in a chat
 * is not asked about again, and a withdrawal in Privacy settings asks again. A decline sends nothing and keeps nothing.
 */
export function agreeToCloudSend(
  model: string | null | undefined,
  models: Served[],
  kept: Agreed,
  ask: (providers: string[]) => Promise<boolean>,
): Promise<boolean> {
  const providers = cloudProviders(model, models);
  return agreeTo(providers, kept, () => ask(providers));
}

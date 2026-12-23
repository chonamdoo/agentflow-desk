import type { SnapshotProviderDescriptor } from "@codeden/contracts";
import type { HarnessId } from "@codeden/contracts/bots";

export interface BindingHarnessChoice {
  readonly harness: HarnessId;
  readonly label: string;
}

export function bindingHarnessChoices(
  listed: readonly HarnessId[],
  providers: readonly SnapshotProviderDescriptor[] | undefined,
): readonly BindingHarnessChoice[] {
  const labels = new Map<HarnessId, string>(listed.map((harness) => [harness, harness]));
  for (const provider of providers ?? []) {
    const names = [provider.id, ...(provider.aliases ?? [])];
    const harness = names.find((name) => labels.has(name)) ?? provider.id;
    labels.set(harness, provider.displayName?.trim() || harness);
  }
  return Array.from(labels, ([harness, label]) => ({ harness, label }));
}

export function bindingHarnessLabel(
  choices: readonly BindingHarnessChoice[],
  harness: HarnessId,
): string {
  return choices.find((choice) => choice.harness === harness)?.label ?? harness;
}

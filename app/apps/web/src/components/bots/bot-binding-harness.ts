import type { SnapshotProviderDescriptor } from "@codeden/contracts";
import type { HarnessId, ProviderAuthMode } from "@codeden/contracts/bots";

export interface BindingHarnessChoice {
  readonly harness: HarnessId;
  readonly label: string;
  readonly authMode: ProviderAuthMode;
}

function signInMode(provider: SnapshotProviderDescriptor): ProviderAuthMode {
  return provider.loginCommand === null && provider.loginDeferredToSession !== true
    ? "none"
    : "host_cli_login";
}

export function bindingHarnessChoices(
  listed: readonly HarnessId[],
  providers: readonly SnapshotProviderDescriptor[] | undefined,
): readonly BindingHarnessChoice[] {
  const choices = new Map<HarnessId, BindingHarnessChoice>(
    listed.map((harness) => [harness, { harness, label: harness, authMode: "host_cli_login" }]),
  );
  for (const provider of providers ?? []) {
    const names = [provider.id, ...(provider.aliases ?? [])];
    const harness = names.find((name) => choices.has(name)) ?? provider.id;
    choices.set(harness, {
      harness,
      label: provider.displayName?.trim() || harness,
      authMode: signInMode(provider),
    });
  }
  return Array.from(choices.values());
}

export function bindingHarnessLabel(
  choices: readonly BindingHarnessChoice[],
  harness: HarnessId,
): string {
  return choices.find((choice) => choice.harness === harness)?.label ?? harness;
}

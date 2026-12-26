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
  const listedSet = new Set(listed);
  const choices = new Map<HarnessId, BindingHarnessChoice>();
  for (const provider of providers ?? []) {
    const harness =
      provider.botBindingHarness ??
      [provider.id, ...(provider.aliases ?? [])].find((name) => listedSet.has(name)) ??
      provider.id;
    choices.set(harness, {
      harness,
      label: provider.displayName?.trim() || harness,
      authMode: signInMode(provider),
    });
  }
  for (const harness of listed) {
    if (!choices.has(harness)) {
      choices.set(harness, { harness, label: harness, authMode: "host_cli_login" });
    }
  }
  return Array.from(choices.values());
}

export function bindingHarnessLabel(
  choices: readonly BindingHarnessChoice[],
  harness: HarnessId,
): string {
  return choices.find((choice) => choice.harness === harness)?.label ?? harness;
}

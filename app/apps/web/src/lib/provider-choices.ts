import { agentConfigFeatures, type SnapshotProviderDescriptor } from "@codeden/contracts";
import { useOptionalSnapshotData } from "./queries";

export function providerDisplayName(
  providers: readonly SnapshotProviderDescriptor[],
  id: string,
  names: Readonly<Record<string, string>>,
): string {
  const known = Object.hasOwn(names, id) ? names[id] : undefined;
  return known || providers.find((p) => p.id === id)?.displayName || id;
}

export function useProviderChoices(names: Readonly<Record<string, string>>) {
  const providers = useOptionalSnapshotData((s) => s.providers, undefined) ?? [];
  const label = (id: string) => providerDisplayName(providers, id, names);
  const ids: readonly string[] =
    providers.length > 0 ? providers.map((p) => p.id) : Object.keys(agentConfigFeatures);
  return { ids, first: ids[0] ?? "", label };
}

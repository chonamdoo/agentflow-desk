import { AgentConfigProvider } from "@codeden/contracts";
import { useOptionalSnapshotData } from "./queries";

export function useProviderChoices(names: Readonly<Record<string, string>>) {
  const providers = useOptionalSnapshotData((s) => s.providers, undefined) ?? [];
  const label = (id: string) => names[id] ?? providers.find((p) => p.id === id)?.displayName ?? id;
  const ids: readonly string[] =
    providers.length > 0 ? providers.map((p) => p.id) : AgentConfigProvider.options;
  return { ids, first: ids[0] ?? "", label };
}

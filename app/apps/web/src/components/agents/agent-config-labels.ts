import type {
  AgentConfigProvider,
  AgentConfigScope,
  HookHandler,
  SnapshotProviderDescriptor,
} from "@codeden/contracts";
import { providerDisplayName } from "@/lib/provider-choices";

export const SCOPE_LABELS: Record<AgentConfigScope, string> = {
  user: "User",
  project: "Project (shared)",
  local: "Local (private)",
};

export const PROVIDER_LABELS: Record<AgentConfigProvider, string> = {
  claude: "Claude Code",
  codex: "Codex",
  agy: "Antigravity",
};

export function providerName(
  providers: readonly SnapshotProviderDescriptor[],
  id: string,
  names: Readonly<Record<string, string>> = PROVIDER_LABELS,
): string {
  return providerDisplayName(providers, id, names);
}

export function hookSummary(h: HookHandler): string {
  const main = h.command ?? h.url ?? h.prompt;
  if (main) return main;
  if (typeof h.server === "string" && typeof h.tool === "string") return `${h.server} · ${h.tool}`;
  const { type: _type, timeout: _timeout, ...rest } = h;
  return JSON.stringify(rest);
}

import type { SnapshotProviderDescriptor } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { type SetStateAction, useMemo, useState } from "react";
import { z } from "zod";
import {
  evaluateProjectSkillTrust,
  isSlashSkillAllowedForProject,
} from "@/components/project/project-skills-approval";
import { serverOrigin, useClient } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import { type SideChatSlashCommand, withSideChatCommands } from "./side-chat-command";
import {
  isValidSlashCommandEntryShape,
  normalizeSlashCommandProvider,
} from "./slash-command-compat";
import { orderSuggestions, type Suggestion } from "./suggestion-menu";
import { detectTrigger, rankCommands, type Trigger } from "./trigger";

const EMPTY_PROVIDERS: readonly SnapshotProviderDescriptor[] = [];

const BOTS_STALE_TIME_MS = 60_000;
const MENTIONS_STALE_TIME_MS = 30_000;
const COMMANDS_STALE_TIME_MS = 60_000;
const MENTION_DEBOUNCE_MS = 120;

function suggestionKey(item: Suggestion): string {
  return `${item.icon}:${item.id}`;
}

function resolveActiveIndex(
  items: readonly Suggestion[],
  selection: { resetKey: string; index: number; key: string | null },
  resetKey: string,
): number {
  if (items.length === 0 || selection.resetKey !== resetKey) return 0;
  if (selection.key !== null) {
    const match = items.findIndex((item) => suggestionKey(item) === selection.key);
    if (match !== -1) return match;
  }
  return Math.max(0, Math.min(selection.index, items.length - 1));
}

function waitWithSignal(ms: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) return Promise.reject(new DOMException("Aborted", "AbortError"));
  return new Promise<void>((resolve, reject) => {
    const onAbort = () => {
      window.clearTimeout(timer);
      reject(new DOMException("Aborted", "AbortError"));
    };
    const timer = window.setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

/**
 * Where `@` and `/` suggestions come from: a session (its worktree, its provider's commands),
 * or a project and the provider a New session draft would start with (none when no provider is
 * ready: no `/` entries).
 */
export type SuggestionSource =
  | {
      kind: "session";
      sessionId: string;
      provider?: string | null;
      homeMentions?: boolean;
      sideChatDisabledReason?: string | null;
    }
  | { kind: "project"; projectId: string; provider: string | null; allowBots?: boolean }
  | {
      kind: "role";
      role: "orchestrator" | "pm";
      projectId: string | null;
      provider: string | null;
      allowBots?: boolean;
      sideChatDisabledReason?: string | null;
    };

/** Suggestions for the active `@` or `/` trigger at the caret. */
export function useSuggestions(
  source: SuggestionSource,
  text: string,
  caret: number,
  options?: { readonly allowCommand?: boolean },
) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang, t } = useI18n();
  const providers = useOptionalSnapshotData((s) => s.providers ?? EMPTY_PROVIDERS, EMPTY_PROVIDERS);
  const allowCommand = options?.allowCommand ?? true;
  const trigger: Trigger | null = useMemo(() => {
    const detected = detectTrigger(text, caret);
    if (detected?.kind === "command" && !allowCommand) return null;
    return detected;
  }, [allowCommand, text, caret]);
  const [dismissed, setDismissed] = useState<{ start: number; scope: string } | null>(null);
  const resolvedProvider = normalizeSlashCommandProvider(
    source.kind === "role" && source.projectId
      ? (source.provider ?? providers[0]?.id ?? null)
      : source.provider,
    providers,
  );
  const commandsSourceKey =
    source.kind === "session"
      ? [source.sessionId, resolvedProvider]
      : source.kind === "project"
        ? ["project", source.projectId, resolvedProvider]
        : ["role", source.role, source.projectId, resolvedProvider];
  const mentionSourceKey =
    source.kind === "session"
      ? [source.sessionId]
      : source.kind === "project"
        ? ["project", source.projectId]
        : ["role", source.role, source.projectId];

  const epoch = useComposerDraftAuthEpoch();
  const auth = useConnectionStore((s) => s.auth);
  const accountScope = useConnectionStore(
    (s) => s.draftScope?.accountScope ?? s.accountScope ?? null,
  );
  const unauthorized = auth === "unauthorized";
  const authScope = `${epoch}\0${accountScope ?? ""}`;

  const home = source.kind === "role" && source.role === "orchestrator" && !source.projectId;
  const allowBots =
    home ||
    (source.kind === "session" && source.homeMentions === true) ||
    ((source.kind === "project" || source.kind === "role") && source.allowBots === true);
  const mentionsSupported = source.kind !== "role" || Boolean(source.projectId);
  const commandsSupported =
    source.kind === "session"
      ? true
      : source.kind === "project"
        ? Boolean(resolvedProvider)
        : Boolean(source.projectId ? resolvedProvider : client.listGlobalSlashCommands);

  const mentionQuery = trigger?.kind === "mention" ? trigger.query : null;
  const botsQueryKey = ["composer-bots", authScope] as const;
  const commandsQueryKey =
    source.kind === "role" && source.projectId
      ? (["commands", "role", source.role, source.projectId, resolvedProvider, authScope] as const)
      : (["commands", ...commandsSourceKey, authScope] as const);

  const fetchCommands = (signal?: AbortSignal) => {
    if (source.kind === "session") {
      return resolvedProvider
        ? client.listSlashCommands(source.sessionId, signal, resolvedProvider)
        : client.listSlashCommands(source.sessionId, signal);
    }
    if (source.kind === "project") {
      return resolvedProvider
        ? client.listProjectSlashCommands(source.projectId, resolvedProvider, signal)
        : Promise.resolve([]);
    }
    if (source.projectId) {
      return resolvedProvider
        ? client.listProjectSlashCommands(source.projectId, resolvedProvider, signal)
        : Promise.resolve([]);
    }
    return client.listGlobalSlashCommands
      ? client.listGlobalSlashCommands(resolvedProvider ?? undefined, signal)
      : Promise.resolve([]);
  };

  const bots = useQuery({
    queryKey: botsQueryKey,
    enabled: !unauthorized && allowBots && trigger?.kind === "mention",
    queryFn: ({ signal }) => fetchBotsRoster(signal),
    staleTime: BOTS_STALE_TIME_MS,
    retry: false,
  });
  const mentions = useQuery({
    queryKey: ["mentions", ...mentionSourceKey, mentionQuery, authScope],
    queryFn: async ({ signal }) => {
      const query = mentionQuery ?? "";
      if (query.length > 0) {
        await waitWithSignal(MENTION_DEBOUNCE_MS, signal);
      }
      if (source.kind === "session") return client.searchMentions(source.sessionId, query, signal);
      if (source.kind === "project") {
        return client.searchProjectMentions(source.projectId, query, signal);
      }
      return source.projectId
        ? client.searchProjectMentions(source.projectId, query, signal)
        : Promise.resolve([]);
    },
    enabled: !unauthorized && mentionsSupported && mentionQuery !== null,
    staleTime: MENTIONS_STALE_TIME_MS,
    placeholderData: (previousData, previousQuery) => {
      if (!previousData || !previousQuery || mentionQuery === null) return undefined;
      const prevKey = previousQuery.queryKey;
      if (
        prevKey.length !== mentionSourceKey.length + 3 ||
        prevKey[0] !== "mentions" ||
        prevKey[prevKey.length - 1] !== authScope
      ) {
        return undefined;
      }
      for (let i = 0; i < mentionSourceKey.length; i += 1) {
        if (prevKey[i + 1] !== mentionSourceKey[i]) return undefined;
      }
      return previousData;
    },
  });
  const sessionProjectId = useOptionalSnapshotData(
    (s) =>
      source.kind === "session"
        ? (s.sessions.find((item) => item.id === source.sessionId)?.projectId ?? null)
        : null,
    null,
  );
  const effectiveProjectId =
    source.kind === "project"
      ? source.projectId
      : source.kind === "role"
        ? source.projectId
        : sessionProjectId;
  const projectTrustSupported = Boolean(
    effectiveProjectId && typeof client.agentConfig?.listSkills === "function",
  );
  const commands = useQuery({
    queryKey: commandsQueryKey,
    queryFn: ({ signal }) => fetchCommands(signal),
    enabled: !unauthorized && trigger?.kind === "command" && commandsSupported,
    staleTime: COMMANDS_STALE_TIME_MS,
  });
  const projectSkills = useQuery({
    queryKey: ["agent-config-skills", effectiveProjectId, "project-trust"],
    queryFn: () => client.agentConfig.listSkills(effectiveProjectId),
    enabled: !unauthorized && trigger?.kind === "command" && projectTrustSupported,
    staleTime: 30_000,
    retry: false,
  });

  const prefetch = () => {
    const conn = useConnectionStore.getState();
    if (draftsLocked(conn) || conn.viewOnly || conn.hostMode !== "normal") return;
    if (allowBots) {
      void queryClient.prefetchQuery({
        queryKey: botsQueryKey,
        queryFn: ({ signal }) => fetchBotsRoster(signal),
        staleTime: BOTS_STALE_TIME_MS,
        retry: false,
      });
    }
    if (commandsSupported) {
      void queryClient.prefetchQuery({
        queryKey: commandsQueryKey,
        queryFn: ({ signal }) => fetchCommands(signal),
        staleTime: COMMANDS_STALE_TIME_MS,
      });
    }
    if (projectTrustSupported && effectiveProjectId) {
      void queryClient.prefetchQuery({
        queryKey: ["agent-config-skills", effectiveProjectId, "project-trust"],
        queryFn: () => client.agentConfig.listSkills(effectiveProjectId),
        staleTime: 30_000,
      });
    }
  };

  const sourceKind = source.kind;
  const sideChatDisabledReason =
    source.kind === "project" ? undefined : source.sideChatDisabledReason;

  const items: Suggestion[] = useMemo(() => {
    if (!trigger || unauthorized) return [];
    if (trigger.kind === "mention") {
      const queryLower = trigger.query.toLowerCase();
      const rawFiles = mentions.data ?? [];
      const filteredFiles = mentions.isPlaceholderData
        ? rawFiles.filter((m) => m.path.toLowerCase().includes(queryLower))
        : rawFiles;
      const files: Suggestion[] = filteredFiles.map((m) => ({
        id: m.path,
        label: m.path,
        icon: m.kind,
        insert: `@${m.path}`,
      }));
      if (!allowBots) return files;
      return [...botSuggestions(bots.isError ? [] : (bots.data ?? []), trigger.query), ...files];
    }
    const trustEval = projectTrustSupported
      ? evaluateProjectSkillTrust(projectSkills.data, projectSkills.isError)
      : null;
    const validCommands = (commands.data ?? [])
      .filter(isValidSlashCommandEntryShape)
      .filter((entry) => {
        if (entry.kind !== "skill" || !projectTrustSupported) return true;
        if (projectSkills.isPending || !trustEval) return false;
        const slug = entry.name.toLowerCase().startsWith("skill:")
          ? entry.name.slice("skill:".length)
          : entry.name;
        return isSlashSkillAllowedForProject(slug, trustEval);
      });
    const rawCommands: SideChatSlashCommand[] =
      sourceKind === "session" || sourceKind === "role"
        ? withSideChatCommands(validCommands, sideChatDisabledReason, lang)
        : validCommands;
    const ranked = rankCommands(rawCommands, trigger.query);
    const toSuggestion = (c: SideChatSlashCommand): Suggestion => {
      const isSkill = c.kind === "skill";
      const hasSkillPrefix = c.name.toLowerCase().startsWith("skill:");
      const label = isSkill
        ? `/skill:${hasSkillPrefix ? c.name.slice("skill:".length) : c.name}`
        : `/${c.name}`;
      return {
        id: c.name,
        label,
        description: c.description,
        argumentHint: c.argumentHint ?? (isSkill ? "arguments" : undefined),
        group: isSkill ? "skill" : "command",
        icon: isSkill ? ("skill" as const) : ("command" as const),
        insert: label,
        ...(c.disabledReason ? { disabledReason: c.disabledReason } : {}),
      };
    };
    const commandItems = ranked.filter((c) => c.kind !== "skill").map(toSuggestion);
    const skillItems = ranked.filter((c) => c.kind === "skill").map(toSuggestion);
    return orderSuggestions([...commandItems, ...skillItems]);
  }, [
    trigger,
    unauthorized,
    allowBots,
    bots.isError,
    bots.data,
    mentions.data,
    mentions.isPlaceholderData,
    commands.data,
    projectTrustSupported,
    projectSkills.data,
    projectSkills.isError,
    projectSkills.isPending,
    sourceKind,
    sideChatDisabledReason,
    lang,
  ]);

  const activeSourceKey = trigger?.kind === "mention" ? mentionSourceKey : commandsSourceKey;
  const dismissScope = trigger
    ? `${trigger.kind}\0${activeSourceKey.join("\0")}\0${authScope}`
    : "";
  const open =
    Boolean(trigger) &&
    !(dismissed !== null && dismissed.scope === dismissScope && dismissed.start === trigger?.start);
  const triggerKey = trigger && open ? `${trigger.kind}:${trigger.start}:${trigger.query}` : "";
  const resetKey = `${triggerKey}\0${activeSourceKey.join("\0")}\0${authScope}`;
  const [selection, setSelection] = useState<{
    resetKey: string;
    index: number;
    key: string | null;
  }>({ resetKey, index: 0, key: null });
  const firstItem = open && trigger?.kind === "mention" ? items[0] : undefined;
  const initialItem =
    firstItem && (firstItem.icon === "bot" || !mentions.isPlaceholderData) ? firstItem : undefined;
  const nextSelection =
    selection.resetKey !== resetKey
      ? {
          resetKey,
          index: 0,
          key: initialItem ? suggestionKey(initialItem) : null,
        }
      : selection.key === null && initialItem
        ? {
            resetKey,
            index: 0,
            key: suggestionKey(initialItem),
          }
        : selection;
  if (nextSelection !== selection) setSelection(nextSelection);

  const safeActive = resolveActiveIndex(items, nextSelection, resetKey);
  const setActive = (next: SetStateAction<number>) => {
    setSelection((prev) => {
      const current = resolveActiveIndex(items, prev, resetKey);
      const resolved = typeof next === "function" ? next(current) : next;
      const clamped = items.length > 0 ? Math.max(0, Math.min(resolved, items.length - 1)) : 0;
      const target = items[clamped];
      return {
        resetKey,
        index: clamped,
        key: target ? suggestionKey(target) : null,
      };
    });
  };

  const loading =
    !unauthorized &&
    (trigger?.kind === "mention"
      ? (allowBots && bots.isPending && bots.fetchStatus !== "paused") ||
        (mentionsSupported &&
          mentions.fetchStatus !== "paused" &&
          (mentions.isPending || (mentions.isPlaceholderData && items.length === 0)))
      : (commandsSupported && commands.isPending && commands.fetchStatus !== "paused") ||
        (projectTrustSupported &&
          projectSkills.isPending &&
          projectSkills.fetchStatus !== "paused"));
  return {
    trigger,
    items,
    open,
    /** The active trigger's results have not arrived yet. */
    loading: Boolean(trigger) && loading,
    active: safeActive,
    setActive,
    prefetch,
    dismiss: () => setDismissed(trigger ? { start: trigger.start, scope: dismissScope } : null),
    reopen: () => setDismissed(null),
    title:
      trigger?.kind === "mention"
        ? home
          ? t("nav.bots")
          : allowBots
            ? lang === "ko"
              ? "봇 및 파일"
              : "Bots and files"
            : t("composer.filesTitle")
        : t("composer.commandsAndSkillsTitle"),
  };
}

const roster = z.object({
  bots: z.array(
    z.object({
      botId: z.string().min(1),
      slug: z.string().min(1),
      displayName: z.string().min(1),
      state: z.string(),
    }),
  ),
});

const botsHttp = createFetcher(serverOrigin);

async function fetchBotsRoster(signal?: AbortSignal): Promise<z.infer<typeof roster>["bots"]> {
  return botsHttp.get("/bots", (v) => roster.parse(v).bots, signal ? { signal } : {});
}

export function botSuggestions(rows: z.infer<typeof roster>["bots"], query: string): Suggestion[] {
  const term = query.toLowerCase();
  const active = rows.filter((b) => b.state === "active");
  const owners = new Map<string, Set<string>>();
  for (const bot of active) {
    for (const name of [bot.slug, bot.displayName]) {
      const key = name.replace(/\s/g, "").toLowerCase();
      const ids = owners.get(key) ?? new Set<string>();
      ids.add(bot.botId);
      owners.set(key, ids);
    }
  }
  return active
    .filter((bot) => {
      const slug = bot.slug.toLowerCase();
      return (
        owners.get(slug)?.size === 1 &&
        (bot.displayName.replace(/\s/g, "").toLowerCase().includes(term) || slug.includes(term))
      );
    })
    .map((bot) => ({
      id: bot.botId,
      label: bot.displayName,
      icon: "bot",
      description: `@${bot.slug}`,
      insert: `@${bot.slug}`,
    }));
}

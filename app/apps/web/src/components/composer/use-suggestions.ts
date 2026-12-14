import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { type SideChatSlashCommand, withSideChatCommands } from "./side-chat-command";
import { orderSuggestions, type Suggestion } from "./suggestion-menu";
import { detectTrigger, rankCommands, type Trigger } from "./trigger";

/**
 * Where `@` and `/` suggestions come from: a session (its worktree, its provider's commands),
 * or a project and the provider a New session draft would start with (none when no provider is
 * ready: no `/` entries).
 */
export type SuggestionSource =
  | { kind: "session"; sessionId: string; sideChatDisabledReason?: string | null }
  | { kind: "project"; projectId: string; provider: string | null }
  | {
      kind: "role";
      role: "orchestrator" | "pm";
      projectId: string | null;
      provider: string | null;
      sideChatDisabledReason?: string | null;
    };

/** Suggestions for the active `@` or `/` trigger at the caret. */
export function useSuggestions(source: SuggestionSource, text: string, caret: number) {
  const client = useClient();
  const { lang, t } = useI18n();
  const trigger: Trigger | null = useMemo(() => detectTrigger(text, caret), [text, caret]);
  const [dismissedAt, setDismissedAt] = useState<number | null>(null);
  const [active, setActive] = useState(0);
  const sourceKey =
    source.kind === "session"
      ? [source.sessionId]
      : source.kind === "project"
        ? ["project", source.projectId, source.provider]
        : ["role", source.role, source.projectId, source.provider];

  const mentions = useQuery({
    queryKey: ["mentions", ...sourceKey, trigger?.kind === "mention" ? trigger.query : null],
    queryFn: () => {
      const query = trigger?.query ?? "";
      if (source.kind === "session") return client.searchMentions(source.sessionId, query);
      if (source.kind === "project") return client.searchProjectMentions(source.projectId, query);
      return source.projectId
        ? client.searchProjectMentions(source.projectId, query)
        : Promise.resolve([]);
    },
    enabled: trigger?.kind === "mention" && (source.kind !== "role" || Boolean(source.projectId)),
    staleTime: 30_000,
  });
  const commands = useQuery({
    queryKey: ["commands", ...sourceKey],
    queryFn: () => {
      if (source.kind === "session") return client.listSlashCommands(source.sessionId);
      if (source.kind === "project") {
        return source.provider
          ? client.listProjectSlashCommands(source.projectId, source.provider)
          : Promise.resolve([]);
      }
      if (source.projectId) {
        return client.listProjectSlashCommands(source.projectId, source.provider ?? "claude");
      }
      return client.listGlobalSlashCommands
        ? client.listGlobalSlashCommands(source.provider ?? undefined)
        : Promise.resolve([]);
    },
    enabled: trigger?.kind === "command",
    staleTime: 60_000,
  });

  const items: Suggestion[] = useMemo(() => {
    if (!trigger) return [];
    if (trigger.kind === "mention") {
      return (mentions.data ?? []).map((m) => ({
        id: m.path,
        label: m.path,
        icon: m.kind,
        insert: `@${m.path}`,
      }));
    }
    const rawCommands: SideChatSlashCommand[] =
      source.kind === "session" || source.kind === "role"
        ? withSideChatCommands(commands.data ?? [], source.sideChatDisabledReason, lang)
        : (commands.data ?? []);
    const ranked = rankCommands(rawCommands, trigger.query);
    const toSuggestion = (c: SideChatSlashCommand): Suggestion => {
      const isSkill = c.kind === "skill";
      const label = c.name.startsWith("skill:")
        ? `/${c.name}`
        : isSkill
          ? `/skill:${c.name}`
          : `/${c.name}`;
      return {
        id: c.name,
        label,
        description: c.description,
        argumentHint: c.argumentHint ?? (isSkill ? "arguments" : undefined),
        group: isSkill ? "skill" : "command",
        icon: isSkill ? ("skill" as const) : ("command" as const),
        insert: isSkill ? label : `/${c.name}`,
        ...(c.disabledReason ? { disabledReason: c.disabledReason } : {}),
      };
    };
    const commandItems = ranked.filter((c) => c.kind !== "skill").map(toSuggestion);
    const skillItems = ranked.filter((c) => c.kind === "skill").map(toSuggestion);
    return orderSuggestions([...commandItems, ...skillItems]);
  }, [trigger, mentions.data, commands.data, source, lang]);

  const resetKey = `${trigger ? `${trigger.kind}:${trigger.query}` : ""}\0${sourceKey.join("\0")}`;
  const prevResetKeyRef = useRef(resetKey);
  useEffect(() => {
    if (prevResetKeyRef.current !== resetKey) {
      prevResetKeyRef.current = resetKey;
      setActive(0);
    }
  }, [resetKey]);

  useEffect(() => {
    setActive((prev) => (items.length > 0 ? Math.min(prev, items.length - 1) : 0));
  }, [items.length]);

  const safeActive = items.length > 0 ? Math.min(active, items.length - 1) : 0;
  const open = Boolean(trigger) && dismissedAt !== trigger?.start;
  const query = trigger?.kind === "mention" ? mentions : commands;
  return {
    trigger,
    items,
    open,
    /** The active trigger's results have not arrived yet. */
    loading: Boolean(trigger) && query.isPending,
    active: safeActive,
    setActive,
    dismiss: () => setDismissedAt(trigger?.start ?? null),
    reopen: () => setDismissedAt(null),
    title:
      trigger?.kind === "mention" ? t("composer.filesTitle") : t("composer.commandsAndSkillsTitle"),
  };
}

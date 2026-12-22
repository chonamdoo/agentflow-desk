import type { SlashCommand, UiLanguage } from "@codeden/contracts";
import { translate } from "@/lib/i18n";
import type { TranscriptState } from "@/lib/transcript/reducer";
import type { Translate } from "@/lib/work-tasks";

const SIDE_CHAT_DRAFT_RE = /^\/(side|btw)(?:\s+([\s\S]*))?$/i;
const SIDE_CHAT_NAMES = new Set(["btw", "side"]);

export const SIDE_CHAT_NEEDS_REPLY_REASON = "Available after the first reply.";
export const SIDE_CHAT_NESTED_REASON = "Not available inside a side chat.";

export interface ParsedSideChatDraft {
  command: "btw" | "side";
  question: string;
}

export interface SideChatSlashCommand extends SlashCommand {
  disabledReason?: string;
}

/**
 * Host-owned side-chat slash commands (`/btw` and `/side`), prepended ahead of provider commands
 * in sessions.
 */
export const SIDE_CHAT_COMMANDS: readonly SlashCommand[] = [
  {
    name: "btw",
    description: "Ask a quick read-only side question without changing the main thread",
    argumentHint: "<question>",
    kind: "command",
  },
  {
    name: "side",
    description: "Open a read-only side chat beside this session",
    argumentHint: "<question>",
    kind: "command",
  },
];

/**
 * Parse a leading `/btw` or `/side` command at prompt start only. Returns null for ordinary text
 * or mid-sentence `/btw` mentions.
 */
export function parseSideChatDraft(text: string): ParsedSideChatDraft | null {
  const match = SIDE_CHAT_DRAFT_RE.exec(text);
  if (!match) return null;
  const command = (match[1] ?? "btw").toLowerCase() as "btw" | "side";
  return { command, question: (match[2] ?? "").trim() };
}

/**
 * True once the session's transcript has at least one completed reply (even if a newer turn is
 * currently streaming). Sessions with earlier paged turns on the server also qualify.
 */
export function hasCompletedAssistantReply(transcript: TranscriptState | undefined): boolean {
  if (!transcript) return false;
  if (transcript.earlierTurns > 0 || transcript.hasMoreTurns === true) return true;
  const rootThreadId = transcript.rootThreadId;
  if (!rootThreadId) return false;
  const thread = transcript.threads[rootThreadId];
  if (!thread) return false;
  for (const turnId of thread.turnIds) {
    if (transcript.turns[turnId]?.status === "completed") return true;
  }
  for (const itemId of thread.itemIds) {
    const item = transcript.items[itemId]?.item;
    if (item?.kind === "assistant_message" && item.status === "completed") return true;
  }
  return false;
}

export function withSplitCommand(commands: readonly SlashCommand[], t: Translate): SlashCommand[] {
  return [
    {
      name: "swarm",
      description: t("work.splitDesc"),
      argumentHint: t("work.splitArgument"),
      kind: "command",
    },
    ...commands.filter((command) => command.name.toLowerCase() !== "swarm"),
  ];
}

/**
 * Prepend host-owned `/btw` and `/side` commands ahead of server-provided commands (deduping any
 * provider rows with the same names). When `disabledReason` is provided, both entries carry that
 * lock reason so the menu renders them with the lock icon and explanation.
 */
export function withSideChatCommands(
  commands: readonly SlashCommand[],
  disabledReason?: string | null,
  lang: UiLanguage = "en",
): SideChatSlashCommand[] {
  const filtered: SideChatSlashCommand[] = commands.filter(
    (c) => !SIDE_CHAT_NAMES.has(c.name.toLowerCase()),
  );
  const hostEntries: SideChatSlashCommand[] = SIDE_CHAT_COMMANDS.map((cmd) => {
    const description =
      lang === "en"
        ? cmd.description
        : translate(lang, cmd.name === "btw" ? "composer.btwDesc" : "composer.sideDesc");
    const localized = description === cmd.description ? cmd : { ...cmd, description };
    return disabledReason ? { ...localized, disabledReason } : localized;
  });
  return [...hostEntries, ...filtered];
}

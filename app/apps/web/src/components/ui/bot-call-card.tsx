import { ChevronRight } from "lucide-react";
import { Fragment } from "react";
import { Badge } from "@/components/ui/badge";
import { BotCharacter } from "@/components/ui/bot-character";
import { cn } from "@/lib/utils";

export interface BotCallToolEventLike {
  readonly tool: string;
  readonly status: string;
  readonly summary?: string;
  readonly approvalId?: string | null;
}

export type BotCallDisplayItem =
  | {
      readonly kind: "outgoing";
      readonly id: string;
      readonly modeLabel: string;
      readonly targetName: string;
      readonly preview: string;
      readonly pending: boolean;
    }
  | {
      readonly kind: "incoming";
      readonly id: string;
      readonly senderName: string;
      readonly peerBotId?: string;
      readonly modeLabel: string;
      readonly preview: string;
    }
  | {
      readonly kind: "reply";
      readonly id: string;
      readonly responderName: string;
      readonly peerBotId?: string;
      readonly preview: string;
    };

function mapBotCallModeLabel(rawMode: unknown): string {
  if (typeof rawMode !== "string") {
    return "질문 대상";
  }
  const normalized = rawMode.trim().toLowerCase();
  if (normalized === "ask" || normalized === "question" || normalized === "질문") {
    return "질문 대상";
  }
  if (normalized === "delegate" || normalized === "handoff" || normalized === "일 넘기기") {
    return "일 넘기기 대상";
  }
  if (
    normalized === "notify" ||
    normalized === "inform" ||
    normalized === "소식" ||
    normalized === "소식 전달"
  ) {
    return "소식 전달";
  }
  return rawMode.trim() || "질문 대상";
}

function readStringField(obj: Record<string, unknown>, keys: readonly string[]): string {
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === "string" && val.trim().length > 0) {
      return val.trim();
    }
  }
  return "";
}

export function isBotCallToolEvent(ev: BotCallToolEventLike): boolean {
  return parseSingleBotCallEvent(ev, 0) !== null;
}

function parseSingleBotCallEvent(
  ev: BotCallToolEventLike,
  index: number,
): BotCallDisplayItem | null {
  const raw = ev.summary?.trim();
  if (!raw || !raw.startsWith("{")) {
    return null;
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return null;
  }
  const obj = parsed as Record<string, unknown>;
  const kind = typeof obj.kind === "string" ? obj.kind.trim() : "";
  if (kind !== "outgoing" && kind !== "incoming" && kind !== "reply") {
    return null;
  }
  const modeLabel = mapBotCallModeLabel(obj.mode);
  const peer =
    readStringField(obj, ["peerBotName", "peer_bot_name", "targetName", "senderName"]) || "다른 봇";
  const peerBotId = readStringField(obj, ["peerBotId", "peer_bot_id"]) || undefined;
  const promptPreview = readStringField(obj, ["promptPreview", "prompt_preview", "preview"]);
  const replyPreview = readStringField(obj, ["replyPreview", "reply_preview"]);
  const id = `${kind}-${index}-${peer}`;

  if (kind === "outgoing") {
    const pending =
      typeof obj.pending === "boolean"
        ? obj.pending
        : ev.status === "awaiting_approval" || ev.status === "pending";
    return {
      kind: "outgoing",
      id,
      modeLabel,
      targetName: peer,
      preview: promptPreview || replyPreview,
      pending,
    };
  }
  if (kind === "incoming") {
    return {
      kind: "incoming",
      id,
      senderName: peer,
      peerBotId,
      modeLabel,
      preview: promptPreview,
    };
  }
  return {
    kind: "reply",
    id,
    responderName: peer,
    peerBotId,
    preview: replyPreview || promptPreview,
  };
}

export function parseBotCallToolEvents(
  toolEvents: readonly BotCallToolEventLike[] | undefined,
): BotCallDisplayItem[] {
  if (!toolEvents || toolEvents.length === 0) {
    return [];
  }
  const out: BotCallDisplayItem[] = [];
  for (let i = 0; i < toolEvents.length; i += 1) {
    const ev = toolEvents[i];
    if (!ev) continue;
    const item = parseSingleBotCallEvent(ev, i);
    if (item) {
      out.push(item);
    }
  }
  return out;
}

export interface BotCallCardListProps {
  readonly items: readonly BotCallDisplayItem[];
  readonly bots?: readonly { botId: string; name: string; avatarSeed?: string | null }[];
  readonly className?: string;
}

export function BotCallCardList({ items, bots = [], className }: BotCallCardListProps) {
  if (items.length === 0) {
    return null;
  }

  return (
    <div data-testid="bot-call-card-list" className={cn("flex flex-col gap-1.5 pt-1", className)}>
      {items.map((item) => {
        if (item.kind === "outgoing") {
          return (
            <div
              key={item.id}
              data-testid={`bot-call-outgoing-${item.id}`}
              className="flex items-center justify-between gap-2 rounded-[var(--r-md,9px)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2.5 py-1.5 text-[length:var(--t-2xs)]"
            >
              <span className="min-w-0 flex-1 truncate font-medium text-[var(--fg2,var(--foreground))]">
                ➤ {item.modeLabel} {item.targetName}
                {item.preview ? ` · ${item.preview}` : ""}
              </span>
              {item.pending ? (
                <Badge tone="needs" className="shrink-0">
                  대기
                </Badge>
              ) : null}
            </div>
          );
        }

        const name = item.kind === "incoming" ? item.senderName : item.responderName;
        const matches = bots.filter((bot) =>
          item.peerBotId ? bot.botId === item.peerBotId : name !== "다른 봇" && bot.name === name,
        );
        const peer = matches.length === 1 ? matches[0] : undefined;
        const face = {
          seed: peer?.avatarSeed,
          fallbackKey: peer?.botId ?? item.peerBotId ?? name,
        };
        if (item.kind === "incoming") {
          return (
            <details
              key={item.id}
              data-testid={`bot-call-incoming-${item.id}`}
              className="group rounded-[var(--r-md,9px)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2.5 py-1.5 text-[length:var(--t-2xs)]"
            >
              <summary className="flex cursor-pointer list-none items-center justify-between gap-2 select-none">
                <span className="flex min-w-0 flex-1 items-center gap-2">
                  <BotCharacter
                    {...face}
                    state="IDLE"
                    size={18}
                    ground="s2"
                    showPip={false}
                    className="shrink-0"
                  />
                  <span className="shrink-0 font-semibold text-[var(--fg,var(--foreground))]">
                    {item.senderName}
                  </span>
                  <span className="min-w-0 truncate text-[var(--fg3,var(--muted-foreground))]">
                    {item.preview || item.modeLabel}
                  </span>
                </span>
                <ChevronRight className="size-3.5 shrink-0 text-[var(--fg3,var(--muted-foreground))] transition-transform group-open:rotate-90" />
              </summary>
              {item.preview ? (
                <div className="mt-1.5 border-t border-[var(--line,var(--border))] pt-1.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2,var(--foreground))]">
                  {item.modeLabel} · {item.preview}
                </div>
              ) : null}
            </details>
          );
        }

        return (
          <details
            key={item.id}
            data-testid={`bot-call-reply-${item.id}`}
            className="group rounded-[var(--r-md,9px)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2.5 py-1.5 text-[length:var(--t-2xs)]"
          >
            <summary className="flex cursor-pointer list-none items-center justify-between gap-2 select-none">
              <span className="flex min-w-0 flex-1 items-center gap-2">
                <BotCharacter
                  {...face}
                  state="IDLE"
                  size={18}
                  ground="s2"
                  showPip={false}
                  className="shrink-0"
                />
                <span className="shrink-0 font-semibold text-[var(--fg,var(--foreground))]">
                  {item.responderName}
                </span>
                <span className="min-w-0 truncate text-[var(--fg3,var(--muted-foreground))]">
                  Re: {item.preview || "응답"}
                </span>
              </span>
              <ChevronRight className="size-3.5 shrink-0 text-[var(--fg3,var(--muted-foreground))] transition-transform group-open:rotate-90" />
            </summary>
            {item.preview ? (
              <div className="mt-1.5 border-t border-[var(--line,var(--border))] pt-1.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2,var(--foreground))]">
                {item.preview}
              </div>
            ) : null}
          </details>
        );
      })}
    </div>
  );
}

type MentionPart =
  | { readonly kind: "text"; readonly value: string }
  | { readonly kind: "mention"; readonly value: string };

const MENTION_BOUNDARY_RE = /[\s,.!?:;)\]}]/;

export function splitMentionParts(text: string, botNames?: readonly string[]): MentionPart[] {
  const sortedNames = [...(botNames ?? [])]
    .map((n) => n.trim())
    .filter((n) => n.length > 0)
    .sort((a, b) => b.length - a.length);

  const parts: MentionPart[] = [];
  let plainStart = 0;
  let i = 0;

  while (i < text.length) {
    const atBoundary = i === 0 || /\s/.test(text[i - 1] ?? "");
    if (atBoundary && text[i] === "@") {
      const afterAt = text.slice(i + 1);
      let matchedLen = 0;

      for (const name of sortedNames) {
        if (afterAt.slice(0, name.length).toLowerCase() === name.toLowerCase()) {
          const nextChar = afterAt[name.length];
          if (nextChar === undefined || MENTION_BOUNDARY_RE.test(nextChar)) {
            matchedLen = 1 + name.length;
            break;
          }
        }
      }

      if (matchedLen === 0 && sortedNames.length === 0) {
        let j = 0;
        while (j < afterAt.length && !MENTION_BOUNDARY_RE.test(afterAt[j] ?? "")) {
          j += 1;
        }
        if (j > 0) {
          matchedLen = 1 + j;
        }
      }

      if (matchedLen > 0) {
        if (i > plainStart) {
          parts.push({ kind: "text", value: text.slice(plainStart, i) });
        }
        parts.push({ kind: "mention", value: text.slice(i, i + matchedLen) });
        i += matchedLen;
        plainStart = i;
        continue;
      }
    }
    i += 1;
  }

  if (plainStart < text.length) {
    parts.push({ kind: "text", value: text.slice(plainStart) });
  }
  return parts;
}

export interface MentionHighlightedTextProps {
  readonly text: string;
  readonly botNames?: readonly string[];
  readonly className?: string;
}

export function MentionHighlightedText({ text, botNames, className }: MentionHighlightedTextProps) {
  const parts = splitMentionParts(text, botNames);
  const hasMention = parts.some((p) => p.kind === "mention");
  if (!hasMention) {
    return <span className={className}>{text}</span>;
  }
  let end = 0;
  const placed = parts.map((part) => {
    const start = end;
    end += part.value.length;
    return { ...part, start };
  });

  return (
    <span className={cn("whitespace-pre-wrap", className)}>
      {placed.map((part) =>
        part.kind === "mention" ? (
          <span
            key={part.start}
            data-testid="mention-pill"
            className="mx-0.5 inline-flex items-center rounded-full border border-[color-mix(in_oklch,var(--ember,var(--primary))_38%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_14%,transparent)] px-2 py-0.5 text-[length:var(--t-2xs)] font-semibold text-[var(--ember,var(--primary))]"
          >
            {part.value}
          </span>
        ) : (
          <Fragment key={part.start}>{part.value}</Fragment>
        ),
      )}
    </span>
  );
}

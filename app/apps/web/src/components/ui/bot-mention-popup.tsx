import { useEffect, useRef } from "react";
import { BotCharacter } from "@/components/ui/bot-character";
import { cn } from "@/lib/utils";

export interface BotMentionCandidate {
  readonly botId: string;
  readonly displayName: string;
  readonly slug: string;
  readonly role: string;
  readonly avatarKey?: string | null;
}

export interface AtMentionQuery {
  readonly start: number;
  readonly end: number;
  readonly query: string;
}

export function extractAtMentionQuery(text: string, cursor: number): AtMentionQuery | null {
  const end = Math.max(0, Math.min(cursor, text.length));
  const before = text.slice(0, end);
  for (let i = before.length - 1; i >= 0; i -= 1) {
    const ch = before[i];
    if (ch !== undefined && /\s/.test(ch)) {
      return null;
    }
    if (ch === "@") {
      if (i > 0) {
        const prev = before[i - 1];
        if (prev !== undefined && !/\s/.test(prev)) {
          return null;
        }
      }
      return {
        start: i,
        end,
        query: before.slice(i + 1),
      };
    }
  }
  return null;
}

export function filterMentionCandidates(
  candidates: readonly BotMentionCandidate[],
  query: string,
): BotMentionCandidate[] {
  const q = query.trim().toLowerCase();
  if (!q) {
    return candidates.slice();
  }
  const prefix: BotMentionCandidate[] = [];
  const substring: BotMentionCandidate[] = [];
  for (const candidate of candidates) {
    const nameLower = candidate.displayName.toLowerCase();
    const slugLower = candidate.slug.toLowerCase();
    const roleLower = candidate.role.toLowerCase();
    if (nameLower.startsWith(q) || slugLower.startsWith(q)) {
      prefix.push(candidate);
    } else if (nameLower.includes(q) || slugLower.includes(q) || roleLower.includes(q)) {
      substring.push(candidate);
    }
  }
  return [...prefix, ...substring];
}

export function applyAtMention(
  text: string,
  range: { readonly start: number; readonly end: number },
  displayName: string,
): { readonly text: string; readonly caret: number } {
  const start = Math.max(0, Math.min(range.start, text.length));
  const end = Math.max(start, Math.min(range.end, text.length));
  const replacement = `@${displayName} `;
  const nextText = `${text.slice(0, start)}${replacement}${text.slice(end)}`;
  return {
    text: nextText,
    caret: start + replacement.length,
  };
}

export interface BotMentionPopupProps {
  readonly id: string;
  readonly candidates: readonly BotMentionCandidate[];
  readonly activeIndex: number;
  readonly onHover: (index: number) => void;
  readonly onPick: (candidate: BotMentionCandidate) => void;
  readonly className?: string;
}

export function BotMentionPopup({
  id,
  candidates,
  activeIndex,
  onHover,
  onPick,
  className,
}: BotMentionPopupProps) {
  const listRef = useRef<HTMLDivElement>(null);
  const clampedActive =
    candidates.length > 0 ? Math.max(0, Math.min(activeIndex, candidates.length - 1)) : 0;

  useEffect(() => {
    const el = listRef.current?.querySelector(`[data-index="${clampedActive}"]`);
    if (el && typeof el.scrollIntoView === "function") {
      el.scrollIntoView({ block: "nearest" });
    }
  }, [clampedActive]);

  if (candidates.length === 0) {
    return null;
  }

  return (
    <div
      data-testid="bot-mention-popup"
      className={cn(
        "absolute inset-x-0 bottom-full z-30 mb-2 rounded-[var(--r-xl,16px)] border border-[var(--line-2,var(--border))] bg-[var(--s3,var(--popover))] p-1.5 shadow-[var(--lift-2,0_6px_18px_-6px_oklch(0_0_0/52%))] animate-rise",
        className,
      )}
    >
      <div
        id={`${id}-title`}
        className="border-b border-[var(--line,var(--border))] px-2.5 py-1.5 text-[11px] font-semibold text-[var(--fg3,var(--muted-foreground))]"
      >
        봇
      </div>
      <div
        ref={listRef}
        id={id}
        role="listbox"
        aria-labelledby={`${id}-title`}
        className="max-h-64 overflow-y-auto pt-1 scroll-thin"
      >
        {candidates.slice(0, 8).map((candidate, index) => {
          const isActive = index === clampedActive;
          return (
            <div
              key={candidate.botId}
              id={`${id}-${encodeURIComponent(candidate.botId)}`}
              role="option"
              tabIndex={-1}
              aria-selected={isActive}
              data-index={index}
              data-testid={`bot-mention-option-${candidate.botId}`}
              onMouseEnter={() => onHover(index)}
              onMouseDown={(event) => {
                event.preventDefault();
                onPick(candidate);
              }}
              className={cn(
                "flex cursor-pointer items-center justify-between gap-2.5 rounded-[var(--r-md,9px)] px-2.5 py-2 text-[13px] transition-colors",
                isActive
                  ? "bg-[var(--s2,var(--accent))]"
                  : "hover:bg-[var(--s2,var(--accent))]",
              )}
            >
              <div className="flex min-w-0 flex-1 items-center gap-2">
                <BotCharacter
                  seed={`${candidate.botId}:${candidate.displayName}`}
                  state="IDLE"
                  size={22}
                  ground={isActive ? "s2" : "s3"}
                  showPip={false}
                  className="shrink-0"
                />
                <span className="truncate font-bold text-[var(--fg,var(--foreground))]">
                  {candidate.displayName}
                </span>
              </div>
              <span className="shrink-0 text-[11px] font-medium text-[var(--fg3,var(--muted-foreground))] whitespace-nowrap">
                채팅 &gt;
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

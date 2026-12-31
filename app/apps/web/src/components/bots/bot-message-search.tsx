import { ChevronDown, ChevronUp, Search, X } from "lucide-react";
import {
  type ReactNode,
  type Ref,
  type RefObject,
  useCallback,
  useEffectEvent,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { sanitizeBotSummaryDisplay } from "./bot-summary-format";
import type { BotChatMessageRow } from "./bots-api";

export function matchingMessages(
  messages: readonly BotChatMessageRow[],
  botId: string,
  conversationId: string | null,
  query: string,
) {
  const term = query.trim().normalize().toLowerCase();
  if (!term || !conversationId) return [];
  return messages.filter(
    (m) =>
      m.botId === botId &&
      m.conversationId === conversationId &&
      (m.role === "user" ? m.content : sanitizeBotSummaryDisplay(m.content))
        .normalize()
        .toLowerCase()
        .includes(term),
  );
}

export interface BotMessageSearchHandle {
  open(): void;
  focusInput(): void;
  dismiss(): void;
}

export function BotMessageSearch({
  ref,
  badges,
  children,
  messages,
  botId,
  conversationId,
  feed,
  hasOlder,
  triggerClassName,
  returnFocusTo,
  onBeforeOpen,
}: {
  ref?: Ref<BotMessageSearchHandle>;
  badges: ReactNode;
  children: ReactNode;
  messages: readonly BotChatMessageRow[];
  botId: string;
  conversationId: string | null;
  feed: RefObject<HTMLDivElement | null>;
  hasOlder: boolean;
  triggerClassName?: string;
  returnFocusTo?: RefObject<HTMLElement | null>;
  onBeforeOpen?: () => boolean;
}) {
  const ko = useI18n().lang === "ko";
  const title = ko ? "대화에서 찾기" : "Find in conversation";
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const attachInput = useCallback((node: HTMLInputElement | null) => {
    input.current = node;
    node?.focus();
  }, []);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [current, setCurrent] = useState<{ row: HTMLElement; id: string } | null>(null);
  const dismiss = () => {
    setQuery("");
    setCurrent(null);
    setOpen(false);
  };
  useImperativeHandle(ref, () => ({
    dismiss,
    open: () => {
      onBeforeOpen?.();
      if (open) input.current?.focus();
      else setOpen(true);
    },
    focusInput: () => input.current?.focus(),
  }));
  const matches = matchingMessages(messages, botId, conversationId, query);
  const selected = matches.findIndex((m) => m.messageId === current?.id);
  const close = () => {
    dismiss();
    if (trigger.current && trigger.current.getClientRects().length > 0) {
      trigger.current.focus();
    } else {
      returnFocusTo?.current?.focus();
    }
  };
  const move = (direction: number) => {
    if (!matches.length) return;
    const from = selected < 0 && direction < 0 ? 0 : selected;
    const match = matches[(from + direction + matches.length) % matches.length];
    if (!match) return;
    const row = feed.current?.querySelector<HTMLElement>(
      `[data-testid="${CSS.escape(`bot-chat-msg-${match.messageId}`)}"]`,
    );
    if (!row) return;
    onBeforeOpen?.();
    setCurrent({ id: match.messageId, row });
  };
  const navigate = (event: KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    if (event.key !== "Enter" && event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape") close();
    else move(event.shiftKey ? -1 : 1);
  };
  const onResultKey = useEffectEvent(navigate);
  const target = selected < 0 ? null : current;
  useLayoutEffect(() => {
    if (!target) return;
    const { row } = target;
    const original = row.getAttribute("tabindex");
    const handle = (event: KeyboardEvent) => {
      if (event.target === row) onResultKey(event);
    };
    row.tabIndex = -1;
    row.addEventListener("keydown", handle);
    row.focus({ preventScroll: true });
    row.scrollIntoView({ block: "center" });
    return () => {
      row.removeEventListener("keydown", handle);
      if (original === null) row.removeAttribute("tabindex");
      else row.setAttribute("tabindex", original);
    };
  }, [target]);
  return (
    <>
      <div className="flex shrink-0 items-center gap-[var(--s1_5u)]">
        {badges}
        <Button
          type="button"
          variant="ghost"
          size="icon"
          ref={trigger}
          aria-label={title}
          aria-expanded={open}
          aria-controls={open ? id : undefined}
          className={triggerClassName}
          onClick={() => {
            if (open) {
              if (onBeforeOpen?.()) {
                input.current?.focus();
                return;
              }
              close();
              return;
            }
            onBeforeOpen?.();
            setOpen(true);
          }}
        >
          <Search />
        </Button>
        {children}
      </div>
      {open && (
        <search
          id={id}
          className="order-last flex w-full min-w-0 flex-wrap items-center gap-[var(--s1u)]"
        >
          <input
            ref={attachInput}
            type="search"
            aria-label={title}
            placeholder={title}
            value={query}
            className="min-w-0 flex-1 rounded-[var(--r-lg)] border bg-background px-[var(--s2u)] text-sm min-h-[var(--sz-control-lg)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] [&::-webkit-search-cancel-button]:hidden"
            onChange={(event) => {
              setQuery(event.target.value);
              setCurrent(null);
            }}
            onKeyDown={(event) => navigate(event.nativeEvent)}
          />
          <output data-testid="bot-message-matches" className="text-xs text-muted-foreground">
            {ko ? `${matches.length}건` : `${matches.length} matches`}
          </output>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            disabled={!matches.length}
            aria-label={ko ? "이전 결과" : "Previous result"}
            onClick={() => move(-1)}
          >
            <ChevronUp />
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            disabled={!matches.length}
            aria-label={ko ? "다음 결과" : "Next result"}
            onClick={() => move(1)}
          >
            <ChevronDown />
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            aria-label={ko ? "대화 검색 닫기" : "Close conversation search"}
            onClick={close}
          >
            <X />
          </Button>
          {hasOlder && (
            <p className="w-full text-xs text-muted-foreground">
              {ko ? "불러온 대화에서만 찾습니다." : "Searching loaded messages only."}
            </p>
          )}
        </search>
      )}
    </>
  );
}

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
import { flushSync } from "react-dom";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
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
  inline = false,
  open: controlledOpen,
  onOpenChange,
  onBeforeOpen,
}: {
  ref?: Ref<BotMessageSearchHandle>;
  badges?: ReactNode;
  children?: ReactNode;
  messages: readonly BotChatMessageRow[];
  botId: string;
  conversationId: string | null;
  feed: RefObject<HTMLDivElement | null>;
  hasOlder: boolean;
  triggerClassName?: string;
  returnFocusTo?: RefObject<HTMLElement | null>;
  inline?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  onBeforeOpen?: () => boolean;
}) {
  const ko = useI18n().lang === "ko";
  const title = ko ? "대화에서 찾기" : "Find in conversation";
  const olderHint = ko ? "불러온 대화에서만 찾습니다." : "Searching loaded messages only.";
  const id = useId();
  const olderHintId = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const savedScrollTopRef = useRef<number | null>(null);
  const wasNearBottomRef = useRef(false);
  const didJumpRef = useRef(false);
  const getScroller = useCallback(
    () => feed.current?.closest<HTMLElement>('[data-testid="bots-content-scroll"]') ?? feed.current,
    [feed],
  );
  const attachInput = useCallback((node: HTMLInputElement | null) => {
    input.current = node;
    node?.focus({ preventScroll: true });
  }, []);
  const [internalOpen, setInternalOpen] = useState(false);
  const isControlled = controlledOpen !== undefined;
  const open = isControlled ? controlledOpen : internalOpen;
  const [query, setQuery] = useState("");
  const [current, setCurrent] = useState<{ row: HTMLElement; id: string } | null>(null);
  const setSearchOpen = useCallback(
    (next: boolean) => {
      if (!isControlled) setInternalOpen(next);
      onOpenChange?.(next);
    },
    [isControlled, onOpenChange],
  );
  const handleOpen = useCallback(() => {
    if (inline) {
      const scroller = getScroller();
      if (scroller) {
        savedScrollTopRef.current = scroller.scrollTop;
        wasNearBottomRef.current =
          scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop <= 48;
      } else {
        savedScrollTopRef.current = null;
        wasNearBottomRef.current = false;
      }
      didJumpRef.current = false;
    }
    onBeforeOpen?.();
    setSearchOpen(true);
  }, [getScroller, inline, onBeforeOpen, setSearchOpen]);
  const dismiss = () => {
    if (!open && !query && !current) return;
    savedScrollTopRef.current = null;
    wasNearBottomRef.current = false;
    didJumpRef.current = false;
    setQuery("");
    setCurrent(null);
    setSearchOpen(false);
  };
  useImperativeHandle(ref, () => ({
    dismiss,
    open: () => {
      if (open) {
        onBeforeOpen?.();
        input.current?.focus({ preventScroll: true });
      } else {
        handleOpen();
      }
    },
    focusInput: () => input.current?.focus({ preventScroll: true }),
  }));
  const matches = matchingMessages(messages, botId, conversationId, query);
  const selected = matches.findIndex((m) => m.messageId === current?.id);
  const close = () => {
    const restoreBottom = inline && wasNearBottomRef.current && !didJumpRef.current;
    const saved = savedScrollTopRef.current;
    savedScrollTopRef.current = null;
    wasNearBottomRef.current = false;
    didJumpRef.current = false;
    setQuery("");
    setCurrent(null);
    if (inline) {
      flushSync(() => setSearchOpen(false));
    } else {
      setSearchOpen(false);
    }
    if (inline) {
      const scroller = getScroller();
      if (scroller) {
        if (restoreBottom) {
          scroller.scrollTop = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
        } else if (saved !== null) {
          scroller.scrollTop = saved;
        }
      }
    }
    if (trigger.current && trigger.current.getClientRects().length > 0) {
      trigger.current.focus({ preventScroll: true });
    } else {
      returnFocusTo?.current?.focus({ preventScroll: true });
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
    didJumpRef.current = true;
    onBeforeOpen?.();
    setCurrent({ id: match.messageId, row });
  };
  const navigate = (event: KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    if (event.key !== "Enter" && event.key !== "Escape") return;
    if (event.key === "Escape" && document.querySelector(".voice-toolbar")) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape") close();
    else move(event.shiftKey ? -1 : 1);
  };
  const onResultKey = useEffectEvent(navigate);
  const onGlobalEscape = useEffectEvent((event: KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
    if (event.altKey || event.ctrlKey || event.metaKey || event.key !== "Escape") return;
    if (
      document.querySelector(
        '.voice-toolbar, [role="dialog"], [role="alertdialog"], [role="menu"], [data-slot="popover-content"]',
      )
    ) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    close();
  });
  useLayoutEffect(() => {
    if (!inline || !open) return;
    document.addEventListener("keydown", onGlobalEscape);
    return () => {
      document.removeEventListener("keydown", onGlobalEscape);
    };
  }, [inline, open]);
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
  const matchLabel =
    inline && !query.trim()
      ? ""
      : selected >= 0 && matches.length > 0
        ? `${selected + 1} / ${matches.length}`
        : ko
          ? `${matches.length}건`
          : `${matches.length} matches`;
  if (inline) {
    return (
      <>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          ref={trigger}
          data-testid="bot-header-search-btn"
          aria-label={title}
          aria-expanded={open}
          aria-controls={open ? id : undefined}
          title={title}
          className={cn("size-10 shrink-0 max-[653px]:size-11", open && "hidden", triggerClassName)}
          onClick={handleOpen}
        >
          <Search aria-hidden="true" />
        </Button>
        {open && (
          <div
            id={id}
            data-testid="bot-header-search-bar"
            className="flex min-w-0 flex-1 flex-nowrap items-center gap-[var(--s1u)] max-[375px]:gap-0.5"
          >
            <div className="flex h-9 min-w-0 flex-1 items-center gap-[var(--s1_5u)] rounded-[var(--r-md)] bg-[var(--well)] px-2.5 text-fg3 focus-within:bg-[var(--s2)] max-[375px]:gap-[var(--s1u)] max-[375px]:px-1.5">
              <Search aria-hidden="true" className="size-4 shrink-0 text-fg3 max-[375px]:hidden" />
              <input
                ref={attachInput}
                type="search"
                enterKeyHint="search"
                data-testid="bot-header-search-input"
                aria-label={title}
                aria-describedby={hasOlder ? olderHintId : undefined}
                placeholder={title}
                title={hasOlder ? olderHint : title}
                value={query}
                className="h-full min-w-0 flex-1 bg-transparent text-sm text-fg placeholder:text-fg4 focus-visible:outline-none [&::-webkit-search-cancel-button]:hidden"
                onChange={(event) => {
                  setQuery(event.target.value);
                  setCurrent(null);
                }}
                onKeyDown={(event) => navigate(event.nativeEvent)}
              />
              <output
                data-testid="bot-message-matches"
                aria-live="polite"
                className={
                  matchLabel
                    ? "shrink-0 whitespace-nowrap text-xs text-fg3 tabular-nums max-[375px]:text-[length:var(--t-3xs)]"
                    : "sr-only"
                }
              >
                {matchLabel}
              </output>
              {hasOlder && (
                <span id={olderHintId} className="sr-only">
                  {olderHint}
                </span>
              )}
            </div>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              data-testid="bot-header-search-prev"
              disabled={!matches.length}
              aria-label={ko ? "이전 결과" : "Previous result"}
              title={ko ? "이전 결과" : "Previous result"}
              className="size-10 shrink-0 max-[653px]:size-11"
              onClick={() => move(-1)}
            >
              <ChevronUp aria-hidden="true" />
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              data-testid="bot-header-search-next"
              disabled={!matches.length}
              aria-label={ko ? "다음 결과" : "Next result"}
              title={ko ? "다음 결과" : "Next result"}
              className="size-10 shrink-0 max-[653px]:size-11"
              onClick={() => move(1)}
            >
              <ChevronDown aria-hidden="true" />
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              data-testid="bot-header-search-close"
              aria-label={ko ? "대화 검색 닫기" : "Close conversation search"}
              title={ko ? "대화 검색 닫기" : "Close conversation search"}
              className="size-10 shrink-0 max-[653px]:size-11"
              onClick={close}
            >
              <X aria-hidden="true" />
            </Button>
          </div>
        )}
      </>
    );
  }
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
            handleOpen();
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

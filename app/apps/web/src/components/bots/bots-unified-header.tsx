import { Link, useRouter } from "@tanstack/react-router";
import {
  AlertTriangle,
  ArrowLeft,
  ChevronDown,
  Ellipsis,
  MessagesSquare,
  Monitor,
  Search,
  Shield,
  ShieldCheck,
} from "lucide-react";
import { type ReactNode, type RefObject, useId, useLayoutEffect, useRef, useState } from "react";
import { Hotkey } from "@/components/common/bits";
import {
  TodayUsageLink,
  useRegisterUnifiedThreadHeader,
  useWorkspaceBarState,
} from "@/components/shell/ambient-bar";
import { MobileBackButton } from "@/components/shell/mobile-nav";
import { Button } from "@/components/ui/design-system";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useI18n } from "@/lib/i18n";
import { runnerStatusText } from "@/lib/runner-status";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useUiStore } from "@/stores/ui";
import { BotAvatar, deriveBotCharacterState } from "./bot-character";
import type { BotRoomSummary, BotRosterItem } from "./bot-workspace";
import type { BotsStatusPayload } from "./bots-api";

export interface BotsUnifiedHeaderProps {
  readonly view: "list" | "bot" | "room";
  readonly botsCount: number;
  readonly activeBot?: BotRosterItem | null;
  readonly activeRoom?: BotRoomSummary | null;
  readonly botHeaderContent?: ReactNode;
  readonly botHeaderSearch?: ReactNode;
  readonly botMenuItems?: ReactNode;
  readonly botSearchOpen?: boolean;
  readonly status: BotsStatusPayload | null;
  readonly viewOnly?: boolean;
  readonly lastDispatchedTicket: string | null;
  readonly estopButton: ReactNode;
  readonly statusMenuRef: (menu: HTMLElement | null) => void;
  readonly openCreateRoomTriggerRef: RefObject<HTMLButtonElement | null>;
  readonly actionsTriggerRef?: RefObject<HTMLButtonElement | null>;
  readonly openingDialogRef?: RefObject<boolean>;
  readonly afterMenuCloseFocusRef?: RefObject<(() => void) | null>;
  readonly onOpenCreateRoom: () => void;
  readonly onOpenCreateBot: () => void;
  readonly onBackToList: () => void;
}

const ROOM_DISABLED_REASON = "봇이 2개 이상 있어야 그룹 대화를 만들 수 있어요";

export function BotsUnifiedHeader({
  view,
  botsCount,
  activeBot = null,
  activeRoom = null,
  botHeaderContent = null,
  botHeaderSearch = null,
  botMenuItems = null,
  botSearchOpen = false,
  status,
  viewOnly = false,
  lastDispatchedTicket,
  estopButton,
  statusMenuRef,
  openCreateRoomTriggerRef,
  actionsTriggerRef: externalActionsTriggerRef,
  openingDialogRef: externalOpeningDialogRef,
  afterMenuCloseFocusRef,
  onOpenCreateRoom,
  onOpenCreateBot,
  onBackToList,
}: BotsUnifiedHeaderProps) {
  const { t } = useI18n();
  const viewport = useViewport();
  const router = useRouter({ warn: false });
  const hasRouter = Boolean(router);
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const openStopAll = useUiStore((s) => s.setStopAllOpen);
  const registerUnifiedHeader = useRegisterUnifiedThreadHeader();
  useLayoutEffect(() => {
    if (!registerUnifiedHeader) return;
    registerUnifiedHeader(1);
    return () => registerUnifiedHeader(-1);
  }, [registerUnifiedHeader]);
  const [connectionOpen, setConnectionOpen] = useState(false);
  const [actionsOpen, setActionsOpen] = useState(false);
  const internalActionsTriggerRef = useRef<HTMLButtonElement>(null);
  const actionsTriggerRef = externalActionsTriggerRef ?? internalActionsTriggerRef;
  const internalOpeningDialogRef = useRef(false);
  const openingDialogRef = externalOpeningDialogRef ?? internalOpeningDialogRef;
  const roomReasonId = useId();

  const {
    socket,
    runner,
    estopActive: shellEstopActive,
    confirmCount,
    runningCount,
    afHold,
    limitedGrade,
  } = useWorkspaceBarState();
  const estopActive = status?.estop === true || shellEstopActive;
  const roomNeedsMoreBots = botsCount < 2;
  const roomDisabled = viewOnly || status?.estop === true || roomNeedsMoreBots;
  const createBotDisabled = viewOnly || status?.estop === true;

  const connectionLabel =
    socket === "closed"
      ? t("ambient.offline")
      : socket === "connecting"
        ? t("ambient.connecting")
        : runningCount > 0
          ? t("ambient.workingCount", { count: runningCount })
          : t("ambient.ready");
  const connectionDotColor =
    socket === "closed"
      ? "var(--failed)"
      : socket === "connecting"
        ? "var(--needs)"
        : runningCount > 0
          ? "var(--running)"
          : "var(--fg3)";

  const titleText =
    view === "bot"
      ? (activeBot?.name ?? t("nav.bots"))
      : view === "room"
        ? (activeRoom?.name ?? t("nav.groupRooms"))
        : t("nav.bots");

  const openEstopDialog = () => {
    openingDialogRef.current = true;
    setActionsOpen(false);
    openStopAll(true);
  };

  const stackHeaderRows = estopActive;
  const isBotHeader = view === "bot";
  const isBotSearching = isBotHeader && botSearchOpen;

  const connectionPopoverContent = (
    <PopoverContent
      align="start"
      data-testid="ambient-connection-popover"
      className="w-72 space-y-[var(--s3u)] p-[var(--s3_5u)] text-[length:var(--t-2xs)]"
    >
      <div className="flex items-center justify-between gap-[var(--s2u)]">
        <div className="flex items-center gap-[var(--s2u)] font-semibold text-fg">
          <Monitor aria-hidden="true" className="size-4 text-fg3" />
          <span>{t("ambient.connectionMenu")}</span>
        </div>
        <span className="rounded-[var(--r-pill)] bg-s2 px-[var(--s2u)] py-[var(--s0_5u)] text-[length:var(--t-3xs)] font-medium text-fg2">
          {socket === "closed" ? t("ambient.offline") : runnerStatusText(socket, runner).label}
        </span>
      </div>
      <p className="text-fg3">{t("ambient.connectionDesc")}</p>
      {hasRouter ? (
        <>
          <TodayUsageLink
            enabled={connectionOpen}
            data-testid="connection-today"
            onSelect={() => setConnectionOpen(false)}
          />
          <div className="flex flex-col gap-[var(--s1u)] pt-[var(--s0_5u)]">
            <Link
              to="/settings/$section"
              params={{ section: "network" }}
              onClick={() => setConnectionOpen(false)}
              className="rounded-[var(--r-md)] px-[var(--s2_5u)] py-[var(--s2u)] text-left text-[length:var(--t-ui)] font-medium text-fg transition-colors hover:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))]"
            >
              {t("ambient.deviceSettings")}
            </Link>
            <Link
              to="/channels"
              onClick={() => setConnectionOpen(false)}
              className="rounded-[var(--r-md)] px-[var(--s2_5u)] py-[var(--s2u)] text-left text-[length:var(--t-ui)] font-medium text-fg transition-colors hover:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))]"
            >
              {t("ambient.channelSettings")}
            </Link>
          </div>
        </>
      ) : null}
    </PopoverContent>
  );

  const runnerStatus = runnerStatusText(socket, runner);
  const showBotConnectionStatus =
    isBotHeader &&
    !estopActive &&
    (socket === "closed" ||
      socket === "connecting" ||
      (runner !== null &&
        (runnerStatus.tone === "failed" ||
          runner.state === "starting" ||
          runner.state === "disconnected")));
  const botStatusLabel =
    socket === "closed"
      ? t("ambient.offline")
      : socket === "connecting"
        ? t("ambient.connecting")
        : runnerStatus.label;
  const botStatusDotColor =
    socket === "closed" || (socket === "open" && runnerStatus.tone === "failed")
      ? "var(--failed)"
      : "var(--needs)";

  const botOfflineButton = showBotConnectionStatus ? (
    <Popover open={connectionOpen} onOpenChange={setConnectionOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          data-testid={
            socket === "closed" ? "bot-header-offline-btn" : "bot-header-connection-status"
          }
          aria-label={`${botStatusLabel}, ${t("ambient.connectionMenu")}`}
          title={socket === "open" ? runnerStatus.detail : botStatusLabel}
          className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded-[var(--r-md)] px-1.5 text-[length:var(--t-2xs)] font-medium text-fg3 transition-colors hover:bg-[var(--hov)] hover:text-fg focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] max-[375px]:w-7 max-[375px]:justify-center max-[375px]:px-1"
        >
          <span
            aria-hidden="true"
            className="size-1.5 shrink-0 rounded-full"
            style={{ background: botStatusDotColor }}
          />
          <span className="max-[375px]:sr-only">{botStatusLabel}</span>
        </button>
      </PopoverTrigger>
      {connectionPopoverContent}
    </Popover>
  ) : null;

  const botNeedsYouLink =
    isBotHeader && !isBotSearching && confirmCount > 0 && hasRouter ? (
      <Link
        to="/inbox"
        data-testid="ambient-needs-you"
        aria-label={t("ambient.needsYou", { count: confirmCount })}
        className="ds-press inline-flex h-7 shrink-0 items-center justify-center gap-[var(--s1u)] whitespace-nowrap rounded-[var(--r-pill)] border border-[var(--warn-line)] bg-[var(--warn-bg)] px-[var(--s2u)] text-[length:var(--t-2xs)] font-semibold text-[var(--warn)] tabular-nums max-[375px]:px-1.5"
      >
        <ShieldCheck aria-hidden="true" className="size-3.5 shrink-0" />
        <span className="md:hidden">{confirmCount}</span>
        <span className="hidden md:inline">{t("ambient.needsYou", { count: confirmCount })}</span>
      </Link>
    ) : null;

  return (
    <div
      data-keep-focus
      data-mobile-topbar-wrap="true"
      data-testid={viewport.phone ? undefined : "ambient-bar"}
      data-socket={socket}
      data-estop={estopActive ? "active" : "idle"}
      className={cn(
        "flex max-h-[50%] shrink-0 gap-x-[var(--s2u)] gap-y-[var(--s1_5u)] overflow-y-auto scroll-thin border-b px-[var(--s2u)] py-[var(--s2u)] max-md:flex-col max-md:items-stretch max-md:gap-0 max-md:border-0 max-md:p-0 md:gap-x-[var(--s3u)] md:px-[var(--s4u)]",
        stackHeaderRows
          ? "flex-col items-stretch"
          : isBotHeader
            ? "flex-nowrap items-center"
            : "flex-wrap items-center xl:flex-nowrap [&:has(search)]:flex-wrap",
        estopActive ? "border-[var(--halt-line)] bg-[var(--halt-bg)]" : "border-line bg-bg",
      )}
    >
      <header
        data-mobile-topbar="true"
        className={cn(
          "flex min-w-0 flex-nowrap items-center gap-x-[var(--s1u)] gap-y-[var(--s1_5u)] max-md:border-b max-md:px-[var(--s2u)] md:gap-x-[var(--s2u)]",
          !isBotHeader && "[&:has(search)]:flex-wrap",
          estopActive ? "max-md:border-[var(--halt-line)]" : "max-md:border-line",
          stackHeaderRows || isBotHeader
            ? "w-full"
            : "max-xl:basis-full max-md:basis-auto xl:flex-1",
        )}
      >
        {view === "list" ? (
          <MobileBackButton className="ml-0" fallbackTo="/" />
        ) : hasRouter ? (
          <Button
            asChild
            variant="ghost"
            size="icon-sm"
            className={cn(
              "shrink-0 max-md:size-[var(--sz-control-lg)]",
              isBotHeader && "size-10 max-[653px]:size-11",
              isBotSearching && "hidden",
            )}
          >
            <Link to="/bots" data-testid="bot-back-to-list-btn" aria-label="봇 목록으로 돌아가기">
              <ArrowLeft aria-hidden="true" />
            </Link>
          </Button>
        ) : (
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            data-testid="bot-back-to-list-btn"
            aria-label="봇 목록으로 돌아가기"
            onClick={onBackToList}
            className={cn(
              "shrink-0 max-md:size-[var(--sz-control-lg)]",
              isBotHeader && "size-10 max-[653px]:size-11",
              isBotSearching && "hidden",
            )}
          >
            <ArrowLeft aria-hidden="true" />
          </Button>
        )}

        <h1 className="sr-only">{t("nav.bots")}</h1>
        {isBotHeader && botHeaderContent ? (
          <>
            {isBotSearching ? (
              <>
                {botOfflineButton}
                {botHeaderSearch}
              </>
            ) : (
              <>
                <fieldset
                  aria-label={titleText}
                  onContextMenu={(event) => {
                    if ((event.target as HTMLElement | null)?.closest("button, a, input")) return;
                    event.preventDefault();
                    setActionsOpen(true);
                  }}
                  className="m-0 flex min-w-0 flex-1 items-center gap-x-[var(--s1_5u)] border-0 p-0"
                >
                  {botHeaderContent}
                  {botOfflineButton}
                  {botNeedsYouLink}
                </fieldset>
                {botHeaderSearch}
              </>
            )}
          </>
        ) : (
          <div
            className={cn(
              "flex min-w-0 items-center gap-[var(--s2u)]",
              view === "list" ? "mr-auto shrink-0" : "flex-1 basis-0",
            )}
          >
            {view === "bot" && activeBot ? (
              <BotAvatar
                bot={activeBot}
                state={deriveBotCharacterState(activeBot.status, activeBot.computerState)}
                size={24}
                ground="var(--bg)"
                decorative
              />
            ) : null}
            <span
              aria-hidden="true"
              title={titleText}
              className={cn(
                "text-[length:var(--t-body)] font-semibold text-fg",
                view === "list" ? "whitespace-nowrap" : "min-w-0 truncate",
              )}
            >
              {titleText}
            </span>
          </div>
        )}

        {estopActive ? (
          <span
            role="status"
            data-testid="ambient-estop-latched"
            aria-label={t("ambient.estopLatched")}
            title={t("ambient.estopLatched")}
            className={cn(
              "inline-flex shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-pill)] border border-[var(--halt-line)] bg-[var(--halt-bg)] px-[var(--s2_5u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-semibold text-[var(--halt-ink)] max-md:px-[var(--s1_5u)] max-md:py-[var(--s1u)]",
              isBotSearching && "hidden",
            )}
          >
            <AlertTriangle aria-hidden="true" className="size-3.5 shrink-0" />
            <span className="max-md:sr-only">{t("ambient.estopLatched")}</span>
          </span>
        ) : !isBotHeader ? (
          <Popover open={connectionOpen} onOpenChange={setConnectionOpen}>
            <PopoverTrigger asChild>
              <button
                type="button"
                data-testid="ambient-connection-menu"
                aria-label={t("ambient.connectionMenu")}
                className="hidden h-[var(--sz-control-md)] shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-md)] px-[var(--s2u)] text-[length:var(--t-ui)] font-medium text-fg3 tabular-nums transition-colors hover:bg-[var(--hov)] hover:text-fg focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] md:inline-flex"
              >
                <span
                  aria-hidden="true"
                  className="size-[calc(var(--s2u)-var(--border-hairline))] rounded-[var(--r-pill)]"
                  style={{ background: connectionDotColor }}
                />
                <span>{connectionLabel}</span>
                <ChevronDown aria-hidden="true" className="size-3.5 opacity-70" />
              </button>
            </PopoverTrigger>
            {connectionPopoverContent}
          </Popover>
        ) : null}

        {!isBotHeader && confirmCount > 0 && hasRouter ? (
          <Link
            to="/inbox"
            data-testid="ambient-needs-you"
            aria-label={t("ambient.needsYou", { count: confirmCount })}
            className="ds-press inline-flex shrink-0 items-center justify-center gap-[var(--s1_5u)] whitespace-nowrap rounded-[var(--r-pill)] border border-[var(--warn-line)] bg-[var(--warn-bg)] px-[var(--s2u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-semibold text-[var(--warn)] tabular-nums max-md:min-h-[var(--sz-control-lg)] max-md:min-w-[var(--sz-control-lg)] md:px-[var(--s2_5u)]"
          >
            <ShieldCheck aria-hidden="true" className="size-3.5 shrink-0" />
            <span className="md:hidden">{confirmCount}</span>
            <span className="hidden md:inline">
              {t("ambient.needsYou", { count: confirmCount })}
            </span>
          </Link>
        ) : null}

        <div
          className={cn("flex shrink-0 items-center gap-[var(--s2u)]", isBotSearching && "hidden")}
        >
          {view === "list" ? (
            <>
              <Button
                size="sm"
                variant="outline"
                className="hidden px-[var(--s2_5u)] md:inline-flex"
                ref={openCreateRoomTriggerRef}
                type="button"
                data-testid="open-create-room-btn"
                disabled={roomDisabled}
                title={roomNeedsMoreBots ? ROOM_DISABLED_REASON : undefined}
                aria-describedby={roomNeedsMoreBots ? roomReasonId : undefined}
                onClick={onOpenCreateRoom}
              >
                새 그룹
              </Button>
              {roomNeedsMoreBots ? (
                <span id={roomReasonId} className="sr-only">
                  {ROOM_DISABLED_REASON}
                </span>
              ) : null}
              <Button
                size="sm"
                variant="default"
                type="button"
                className="whitespace-nowrap px-[var(--s3u)] max-md:min-h-[var(--sz-control-lg)]"
                data-testid="open-create-bot-btn"
                disabled={createBotDisabled}
                onClick={onOpenCreateBot}
              >
                봇 만들기
              </Button>
            </>
          ) : null}

          {!isBotHeader && (
            <button
              type="button"
              data-testid="ambient-palette-trigger"
              aria-label={t("nav.search")}
              onClick={(event) => openPalette(true, event.currentTarget)}
              className="ds-press hidden h-[var(--sz-control-md)] shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-md)] border border-line bg-transparent px-[var(--s2_5u)] text-[length:var(--t-2xs)] font-medium text-fg3 transition-colors hover:bg-[var(--hov)] hover:text-fg focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] lg:inline-flex"
            >
              <Search aria-hidden="true" className="size-3.5 text-fg3" />
              <span>{t("nav.search")}</span>
              <Hotkey keys={formatCombo(shortcut("palette").combo)} />
            </button>
          )}

          <DropdownMenu open={actionsOpen} onOpenChange={setActionsOpen}>
            <DropdownMenuTrigger asChild>
              <Button
                ref={actionsTriggerRef}
                type="button"
                variant="ghost"
                size="icon"
                data-testid="ambient-actions"
                data-opens-stop-all={estopActive ? "" : undefined}
                aria-label={isBotHeader ? t("botMenu.botMenu") : t("ambient.actions")}
                className={
                  isBotHeader
                    ? "size-10 shrink-0 max-[653px]:size-11"
                    : "size-[var(--sz-control-md)] max-md:size-[var(--sz-control-lg)]"
                }
              >
                <Ellipsis aria-hidden="true" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent
              align="end"
              className="w-60"
              onCloseAutoFocus={(event) => {
                if (openingDialogRef.current) {
                  event.preventDefault();
                  openingDialogRef.current = false;
                  const focusTarget = afterMenuCloseFocusRef?.current;
                  if (afterMenuCloseFocusRef) afterMenuCloseFocusRef.current = null;
                  focusTarget?.();
                }
              }}
            >
              {isBotHeader && botMenuItems ? (
                <>
                  {botMenuItems}
                  <DropdownMenuSeparator />
                </>
              ) : null}
              <DropdownMenuLabel className="flex items-center justify-between gap-[var(--s2u)] px-[var(--s2u)] py-[var(--s1_5u)] font-normal">
                <span className="inline-flex min-w-0 items-center gap-[var(--s1_5u)] text-[length:var(--t-2xs)] font-medium text-fg">
                  <span
                    aria-hidden="true"
                    className="size-[calc(var(--s2u)-var(--border-hairline))] shrink-0 rounded-[var(--r-pill)]"
                    style={{ background: connectionDotColor }}
                  />
                  <span className="truncate">{connectionLabel}</span>
                </span>
                <span className="shrink-0 text-[length:var(--t-3xs)] text-fg3">
                  {runnerStatusText(socket, runner).label}
                </span>
              </DropdownMenuLabel>
              <DropdownMenuItem
                onSelect={() => {
                  openingDialogRef.current = true;
                  openPalette(true, actionsTriggerRef.current);
                }}
              >
                <span className="min-w-0 flex-1">{t("nav.search")}</span>
              </DropdownMenuItem>
              {view === "list" ? (
                <DropdownMenuItem
                  data-testid="ambient-create-room-item"
                  disabled={roomDisabled}
                  className="md:hidden"
                  onSelect={() => {
                    openingDialogRef.current = true;
                    onOpenCreateRoom();
                  }}
                >
                  <div className="flex min-w-0 flex-1 flex-col">
                    <span>새 그룹</span>
                    {roomNeedsMoreBots ? (
                      <span className="text-[length:var(--t-3xs)] text-fg3">
                        {ROOM_DISABLED_REASON}
                      </span>
                    ) : null}
                  </div>
                </DropdownMenuItem>
              ) : (
                <DropdownMenuItem
                  disabled={createBotDisabled}
                  onSelect={() => {
                    openingDialogRef.current = true;
                    onOpenCreateBot();
                  }}
                >
                  <span className="min-w-0 flex-1">봇 만들기</span>
                </DropdownMenuItem>
              )}
              {(afHold || limitedGrade) && (
                <div className="flex flex-wrap items-center gap-[var(--s1u)] px-[var(--s2u)] py-[var(--s1u)]">
                  {afHold && (
                    <span
                      data-testid="ambient-hold-chip"
                      className="inline-flex items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-[var(--warn-line)] bg-[var(--warn-bg)] px-[var(--s2u)] py-[var(--s0_5u)] font-mono text-[length:var(--t-3xs)] font-medium text-[var(--warn)]"
                    >
                      {t("ambient.hold", { mode: afHold.mode })}
                    </span>
                  )}
                  {limitedGrade && (
                    <span
                      data-testid="ambient-scope-grade"
                      className="inline-flex items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s2u)] py-[var(--s0_5u)] font-mono text-[length:var(--t-3xs)] text-[var(--fg3)]"
                    >
                      <Shield className="size-3 shrink-0" />
                      <span>{t("ambient.grade", { grade: limitedGrade })}</span>
                    </span>
                  )}
                </div>
              )}
              {hasRouter ? (
                <>
                  <DropdownMenuItem asChild>
                    <Link to="/settings/$section" params={{ section: "network" }}>
                      <span className="min-w-0 flex-1">{t("ambient.deviceSettings")}</span>
                    </Link>
                  </DropdownMenuItem>
                  <DropdownMenuItem asChild>
                    <Link to="/channels">
                      <span className="min-w-0 flex-1">{t("ambient.channelSettings")}</span>
                    </Link>
                  </DropdownMenuItem>
                </>
              ) : null}
              {estopActive ? (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    data-testid="ambient-estop-btn"
                    variant="destructive"
                    onSelect={openEstopDialog}
                    className="max-md:min-h-[var(--sz-control-lg)]"
                  >
                    <span>{t("ambient.releaseEstop")}</span>
                  </DropdownMenuItem>
                </>
              ) : null}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </header>

      {status?.estop ? (
        <div
          className={cn(
            "flex min-w-0 shrink-0 flex-wrap items-center gap-[var(--s2u)] text-[length:var(--t-2xs)] text-failed max-md:border-b max-md:border-line max-md:px-[var(--s3u)] max-md:py-[var(--s1u)]",
            stackHeaderRows ? "w-full" : "max-xl:w-full",
          )}
          data-testid="bots-status-bar"
        >
          <span className="inline-flex shrink-0 items-center gap-[var(--s1_5u)] whitespace-nowrap tabular-nums">
            <MessagesSquare aria-hidden="true" className="size-[var(--sz-icon-sm)] shrink-0" />
            <span className="sr-only">등록된 봇 수</span>
            <span>{botsCount}</span>
          </span>
          <span className="font-semibold">전체 봇 멈춤 활성</span>
          <span>모든 봇 실행이 멈췄습니다.</span>
          <details
            ref={statusMenuRef}
            data-diagnostics-drawer="true"
            className="text-[length:var(--t-2xs)] text-fg3"
          >
            <summary className="cursor-pointer select-none font-medium">문제 해결 정보</summary>
            <div className="mt-[var(--s1u)] flex flex-wrap gap-[var(--s3u)] font-mono">
              <span>Driver: {status.runDriverRunning ? "RUNNING" : "STOPPED"}</span>
              <span>Class B: {status.classBEnabled ? "ON" : "OFF"}</span>
              {status.arbiterOwner ? <span>Arbiter: {status.arbiterOwner}</span> : null}
              {lastDispatchedTicket ? <span>Last Ticket: {lastDispatchedTicket}</span> : null}
            </div>
          </details>
          {estopButton}
        </div>
      ) : null}
    </div>
  );
}

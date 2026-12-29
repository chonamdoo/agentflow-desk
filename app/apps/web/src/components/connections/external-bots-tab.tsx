import {
  EXTERNAL_PAIRED_BOT_GRANT_PAIRING,
  type ExternalBotsCapabilities,
  type IssueExternalBotPairingCodeResponse,
  type PairExternalBotRequest,
} from "@codeden/contracts";
import { Bot, Check, Copy, Lock, MessageSquare, Plus, RefreshCw, Users, X } from "lucide-react";
import { useCallback, useId, useLayoutEffect, useRef, useState } from "react";
import { copyText } from "@/lib/clipboard";
import { useSecondClock } from "@/lib/second-clock";
import { cn } from "@/lib/utils";
import type { ExternalBotRoomAccessResult, PairExternalBotSummary } from "./connections-api";
import {
  EXTERNAL_BOT_CATALOG,
  EXTERNAL_BOT_ROOM_BEHAVIOR_COPY,
  EXTERNAL_BOT_SECURITY_BODY,
  EXTERNAL_BOT_SECURITY_TITLE,
  type ExternalBotCatalogItem,
  type ExternalBotEntry,
  externalBotStatusMeta,
  formatExternalBotErrorKo,
} from "./connections-model";

type ExternalBotSelection =
  | { readonly kind: "paired"; readonly botId: string }
  | { readonly kind: "catalog"; readonly id: string }
  | null;

export type ExternalBotsLoadState =
  | "idle"
  | "loading"
  | "ok"
  | "feature_disabled"
  | "owner_required"
  | "unavailable"
  | "error";

export interface ExternalBotsTabProps {
  readonly search: string;
  readonly pairedBots?: readonly ExternalBotEntry[];
  readonly catalog?: readonly ExternalBotCatalogItem[];
  readonly loadState?: ExternalBotsLoadState;
  readonly loadMessage?: string | null;
  readonly capabilities?: ExternalBotsCapabilities | null;
  readonly capabilitiesPending?: boolean;
  readonly capabilitiesError?: boolean;
  readonly revokingBotId?: string | null;
  readonly onRetryLoad?: () => void;
  readonly onIssuePairingCode?: (input: {
    allowedRoomIds: string[];
    botId?: string;
  }) => Promise<IssueExternalBotPairingCodeResponse>;
  readonly onPairBot?: (input: PairExternalBotRequest) => Promise<PairExternalBotSummary>;
  readonly onDisconnectBot?: (botId: string) => void | Promise<void>;
  readonly serverDisconnected?: boolean;
  readonly roomAuthRequired?: boolean;
  readonly onCheckRoomAccess?: (
    roomId: string,
    signal?: AbortSignal,
  ) => Promise<ExternalBotRoomAccessResult>;
  readonly onOpenRoom?: (roomId: string) => void;
}

function statusToneClass(tone: "neutral" | "muted" | "error" | "amber"): string {
  if (tone === "error") return "text-[var(--failed)]";
  if (tone === "amber") return "text-[var(--amb)]";
  if (tone === "neutral") return "text-[var(--fg2)]";
  return "text-[var(--fg3)]";
}

function formatRemainingCountdown(expiresAtMs: number, nowMs: number): string {
  const remainingMs = expiresAtMs - nowMs;
  if (remainingMs <= 0) return "만료됨";
  const totalSeconds = Math.ceil(remainingMs / 1000);
  if (totalSeconds >= 60) {
    const mins = Math.floor(totalSeconds / 60);
    const secs = totalSeconds % 60;
    return secs > 0 ? `${mins}분 ${secs}초 남음` : `${mins}분 남음`;
  }
  return `${totalSeconds}초 남음`;
}

function parseRoomIds(raw: string): string[] {
  return raw
    .split(/[,\s]+/)
    .map((item) => item.trim())
    .filter((item) => item.length > 0);
}

function securityTitleFromCapabilities(capabilities: ExternalBotsCapabilities | null | undefined): string {
  if (!capabilities) return EXTERNAL_BOT_SECURITY_TITLE;
  const locks = capabilities.fixedSecurityLocks;
  const parts: string[] = [];
  if (locks.includes("read_only")) parts.push("읽기 전용");
  if (locks.includes("no_tools")) parts.push("도구 실행 꺼짐");
  if (parts.length === 0) return EXTERNAL_BOT_SECURITY_TITLE;
  return parts.join(" · ");
}

export function ExternalBotsTab({
  search,
  pairedBots = [],
  catalog = EXTERNAL_BOT_CATALOG,
  loadState = "idle",
  loadMessage = null,
  capabilities = null,
  capabilitiesPending = false,
  capabilitiesError = false,
  revokingBotId = null,
  onRetryLoad,
  onIssuePairingCode,
  onPairBot,
  onDisconnectBot,
  serverDisconnected = false,
  roomAuthRequired = false,
  onCheckRoomAccess,
  onOpenRoom,
}: ExternalBotsTabProps) {
  const openRoomMessageId = useId();
  const mountedRef = useRef(true);
  const openRoomAbortRef = useRef<AbortController | null>(null);
  const openRoomSeqRef = useRef(0);
  const panelMountRef = useCallback((node: HTMLDivElement | null) => {
    mountedRef.current = node !== null;
    if (node === null) {
      openRoomSeqRef.current += 1;
      openRoomAbortRef.current?.abort();
      openRoomAbortRef.current = null;
    }
  }, []);
  const mintSeqRef = useRef(0);
  const pairSeqRef = useRef(0);
  const copySeqRef = useRef(0);
  const revokeSeqRef = useRef(0);

  const [selection, setSelection] = useState<ExternalBotSelection | "closed">(null);
  const [selectedRoomId, setSelectedRoomId] = useState<string | null>(null);
  const [roomOpenState, setRoomOpenState] = useState<{
    readonly key: string;
    readonly seq: number;
    readonly checkingRoomId: string | null;
    readonly error: string | null;
  } | null>(null);
  const activeOpenTargetRef = useRef<{
    key: string;
    botId: string | null;
    roomId: string | null;
    blocked: boolean;
  }>({ key: "", botId: null, roomId: null, blocked: true });
  const [confirmDisconnectId, setConfirmDisconnectId] = useState<string | null>(null);
  const [localRevokingId, setLocalRevokingId] = useState<string | null>(null);
  const [pairingOpen, setPairingOpen] = useState(false);
  const [roomIdsInput, setRoomIdsInput] = useState("");
  const [pairTargetBotId, setPairTargetBotId] = useState("");
  const [issuedCode, setIssuedCode] = useState<IssueExternalBotPairingCodeResponse | null>(null);
  const [copiedCodeValue, setCopiedCodeValue] = useState<string | null>(null);
  const [minting, setMinting] = useState(false);
  const [pairCodeInput, setPairCodeInput] = useState("");
  const [pairBotId, setPairBotId] = useState("");
  const [pairDisplayName, setPairDisplayName] = useState("");
  const [pairRole, setPairRole] = useState("보조");
  const [pairProviderId, setPairProviderId] = useState("muse_ai");
  const [pairEndpointUrl, setPairEndpointUrl] = useState("");
  const [pairingBusy, setPairingBusy] = useState(false);
  const [pairingError, setPairingError] = useState<string | null>(null);
  const [pairingNotice, setPairingNotice] = useState<string | null>(null);

  const nowMs = useSecondClock(issuedCode !== null);
  const codeExpired = issuedCode !== null && issuedCode.expiresAtMs <= nowMs;
  const isSubmittedCodeExpired = Boolean(
    issuedCode && codeExpired && pairCodeInput.trim() === issuedCode.code,
  );
  const copiedCode = issuedCode !== null && copiedCodeValue === issuedCode.code;
  const activeRevokingId = revokingBotId ?? localRevokingId;
  const anyActionBusy = minting || pairingBusy || activeRevokingId !== null;
  const capabilitiesResolved = !capabilitiesPending && !capabilitiesError && capabilities !== null;
  const canMintOrPair =
    capabilitiesResolved && capabilities.pairingSupported === true && loadState === "ok";
  const canRevoke =
    capabilitiesResolved && capabilities.oneClickRevoke === true && loadState === "ok";
  const pairingAllowed =
    canMintOrPair && Boolean(onIssuePairingCode) && Boolean(onPairBot);
  const showPairingDisabledNotice =
    capabilitiesResolved && capabilities.pairingSupported === false && loadState !== "feature_disabled";

  const securityTitle = securityTitleFromCapabilities(capabilities);
  const query = search.trim().normalize("NFC").toLowerCase();
  const filteredPaired = pairedBots.filter((bot) => {
    if (!query) return true;
    return [bot.displayName, bot.providerLabel, bot.summary]
      .join(" ")
      .normalize("NFC")
      .toLowerCase()
      .includes(query);
  });
  const filteredCatalog = catalog.filter((item) => {
    if (!query) return true;
    return [item.displayName, item.providerLabel, item.summary, item.statusLabel]
      .join(" ")
      .normalize("NFC")
      .toLowerCase()
      .includes(query);
  });

  const effectiveSelection: ExternalBotSelection =
    selection === "closed"
      ? null
      : selection?.kind === "paired" && pairedBots.some((bot) => bot.botId === selection.botId)
        ? selection
        : selection?.kind === "catalog" && catalog.some((item) => item.id === selection.id)
          ? selection
          : pairedBots[0]
            ? { kind: "paired", botId: pairedBots[0].botId }
            : catalog[0]
              ? { kind: "catalog", id: catalog[0].id }
              : null;

  const selectedPaired =
    effectiveSelection?.kind === "paired"
      ? (pairedBots.find((bot) => bot.botId === effectiveSelection.botId) ?? null)
      : null;
  const selectedCatalog: ExternalBotCatalogItem | null =
    effectiveSelection?.kind === "catalog"
      ? (catalog.find((item) => item.id === effectiveSelection.id) ?? null)
      : null;
  const selectedRoom = selectedPaired
    ? (selectedPaired.rooms.find((room) => room.roomId === selectedRoomId) ??
      selectedPaired.rooms[0] ??
      null)
    : null;
  const openRoomBlockedReason = selectedPaired
    ? selectedPaired.rooms.length === 0
      ? "연결된 대화가 없어 열 수 없어요."
      : !onOpenRoom
        ? "지금 화면에서는 대화를 열 수 없어요."
        : serverDisconnected
          ? "서버 연결이 끊겨 대화를 열 수 없어요. 다시 연결한 뒤 시도해 주세요."
          : roomAuthRequired
            ? "다시 로그인한 뒤 대화를 열 수 있어요."
            : null
    : null;
  const selectedPairedBotId = selectedPaired?.botId ?? null;
  const selectedTargetRoomId = selectedRoom?.roomId ?? null;
  const openRoomBlocked = Boolean(openRoomBlockedReason);
  const openRoomTargetKey = `${selectedPairedBotId ?? ""}\0${selectedTargetRoomId ?? ""}\0${openRoomBlockedReason ?? ""}`;
  useLayoutEffect(() => {
    openRoomSeqRef.current += 1;
    openRoomAbortRef.current?.abort();
    openRoomAbortRef.current = null;
    activeOpenTargetRef.current = {
      key: openRoomTargetKey,
      botId: selectedPairedBotId,
      roomId: selectedTargetRoomId,
      blocked: openRoomBlocked,
    };
    setRoomOpenState((prev) => (prev === null ? prev : null));
    return () => {
      openRoomSeqRef.current += 1;
      openRoomAbortRef.current?.abort();
      openRoomAbortRef.current = null;
    };
  }, [openRoomTargetKey, selectedPairedBotId, selectedTargetRoomId, openRoomBlocked]);
  const checkingRoomId =
    roomOpenState && roomOpenState.key === openRoomTargetKey ? roomOpenState.checkingRoomId : null;
  const roomOpenError =
    roomOpenState && roomOpenState.key === openRoomTargetKey ? roomOpenState.error : null;
  const openRoomMessage = openRoomBlockedReason ?? roomOpenError;

  const resetRoomOpenState = useCallback(() => {
    openRoomSeqRef.current += 1;
    openRoomAbortRef.current?.abort();
    openRoomAbortRef.current = null;
    setRoomOpenState(null);
  }, []);

  const handleOpenSelectedRoom = async () => {
    if (
      !selectedPaired ||
      !selectedRoom ||
      !onOpenRoom ||
      openRoomBlockedReason ||
      anyActionBusy ||
      checkingRoomId !== null
    ) {
      return;
    }
    if (!onCheckRoomAccess) {
      setRoomOpenState(null);
      onOpenRoom(selectedRoom.roomId);
      return;
    }
    const seq = ++openRoomSeqRef.current;
    openRoomAbortRef.current?.abort();
    const controller = new AbortController();
    openRoomAbortRef.current = controller;
    const targetKey = openRoomTargetKey;
    const targetBotId = selectedPaired.botId;
    const targetRoomId = selectedRoom.roomId;
    setRoomOpenState({ key: targetKey, seq, checkingRoomId: targetRoomId, error: null });
    try {
      const access = await onCheckRoomAccess(targetRoomId, controller.signal);
      if (
        !mountedRef.current ||
        controller.signal.aborted ||
        openRoomSeqRef.current !== seq ||
        activeOpenTargetRef.current.key !== targetKey ||
        activeOpenTargetRef.current.botId !== targetBotId ||
        activeOpenTargetRef.current.roomId !== targetRoomId ||
        activeOpenTargetRef.current.blocked
      ) {
        return;
      }
      if (access.kind === "accessible") {
        onOpenRoom(access.roomId);
        return;
      }
      setRoomOpenState({ key: targetKey, seq, checkingRoomId: null, error: access.message });
    } catch (err) {
      if ((err instanceof DOMException || err instanceof Error) && err.name === "AbortError") {
        return;
      }
      if (
        !mountedRef.current ||
        controller.signal.aborted ||
        openRoomSeqRef.current !== seq ||
        activeOpenTargetRef.current.key !== targetKey ||
        activeOpenTargetRef.current.botId !== targetBotId ||
        activeOpenTargetRef.current.roomId !== targetRoomId ||
        activeOpenTargetRef.current.blocked
      ) {
        return;
      }
      setRoomOpenState({
        key: targetKey,
        seq,
        checkingRoomId: null,
        error: "서버 연결이 끊겨 대화를 열 수 없어요. 다시 연결한 뒤 시도해 주세요.",
      });
    } finally {
      if (openRoomAbortRef.current === controller) {
        openRoomAbortRef.current = null;
      }
      if (mountedRef.current) {
        setRoomOpenState((prev) =>
          prev && prev.seq === seq && prev.checkingRoomId !== null
            ? { ...prev, checkingRoomId: null }
            : prev,
        );
      }
    }
  };

  const closePairingPanel = () => {
    mintSeqRef.current += 1;
    copySeqRef.current += 1;
    setPairingOpen(false);
    setIssuedCode(null);
    setPairCodeInput("");
    setPairTargetBotId("");
    setPairProviderId("muse_ai");
    setPairEndpointUrl("");
    setCopiedCodeValue(null);
    setPairingError(null);
  };

  const openReconnectPairing = (bot: ExternalBotEntry) => {
    if (!pairingAllowed || anyActionBusy || bot.status !== "disconnected") return;
    resetRoomOpenState();
    mintSeqRef.current += 1;
    copySeqRef.current += 1;
    setIssuedCode(null);
    setPairCodeInput("");
    setCopiedCodeValue(null);
    setPairingError(null);
    setPairingNotice(null);
    setPairTargetBotId(bot.botId);
    setPairBotId(bot.botId);
    setPairDisplayName(bot.displayName);
    setPairRole(bot.summary);
    setPairProviderId(bot.providerId ?? "muse_ai");
    setPairEndpointUrl(bot.endpointUrl ?? "");
    setRoomIdsInput(bot.rooms.map((room) => room.roomId).join(", "));
    setPairingOpen(true);
  };

  const handleMintCode = async () => {
    if (!onIssuePairingCode || !pairingAllowed || anyActionBusy) return;
    resetRoomOpenState();
    const seq = ++mintSeqRef.current;
    copySeqRef.current += 1;
    const targetBotId = pairTargetBotId.trim();
    setMinting(true);
    setPairingError(null);
    setPairingNotice(null);
    setCopiedCodeValue(null);
    try {
      const issued = await onIssuePairingCode({
        allowedRoomIds: parseRoomIds(roomIdsInput),
        ...(targetBotId ? { botId: targetBotId } : {}),
      });
      if (!mountedRef.current || mintSeqRef.current !== seq) return;
      setIssuedCode(issued);
      setPairCodeInput(issued.code);
      if (issued.targetBotId) {
        setPairBotId(issued.targetBotId);
      }
      setPairingNotice("1회용 연결 코드를 발급했어요. 제한 시간 안에 연결을 마쳐 주세요.");
    } catch (err) {
      if (!mountedRef.current || mintSeqRef.current !== seq) return;
      setIssuedCode(null);
      setPairingError(formatExternalBotErrorKo(err));
    } finally {
      if (mountedRef.current && mintSeqRef.current === seq) {
        setMinting(false);
      }
    }
  };

  const handleCopyCode = () => {
    if (!issuedCode || codeExpired) return;
    const seq = ++copySeqRef.current;
    const codeSnapshot = issuedCode.code;
    void copyText(codeSnapshot).then((ok) => {
      if (!mountedRef.current || copySeqRef.current !== seq) return;
      if (ok) {
        setCopiedCodeValue(codeSnapshot);
      } else {
        setCopiedCodeValue(null);
        setPairingError("클립보드에 복사하지 못했어요. 코드를 직접 선택해 복사해 주세요.");
      }
    });
  };

  const handlePairSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!onPairBot || !pairingAllowed || anyActionBusy || isSubmittedCodeExpired) return;
    resetRoomOpenState();
    const trimmedCode = pairCodeInput.trim();
    const trimmedBotId = pairBotId.trim();
    const trimmedName = pairDisplayName.trim();
    const trimmedRole = pairRole.trim();
    if (!trimmedCode || !trimmedBotId || !trimmedName || !trimmedRole) {
      setPairingError("연결 코드, 봇 ID, 이름, 역할을 모두 입력해 주세요.");
      return;
    }
    const trimmedEndpointUrl = pairEndpointUrl.trim();
    const seq = ++pairSeqRef.current;
    setPairingBusy(true);
    setPairingError(null);
    setPairingNotice(null);
    try {
      const paired = await onPairBot({
        grantType: EXTERNAL_PAIRED_BOT_GRANT_PAIRING,
        code: trimmedCode,
        botId: trimmedBotId,
        displayName: trimmedName,
        role: trimmedRole,
        providerId: pairProviderId,
        ...(trimmedEndpointUrl ? { endpointUrl: trimmedEndpointUrl } : {}),
      });
      if (!mountedRef.current || pairSeqRef.current !== seq) return;
      copySeqRef.current += 1;
      setIssuedCode(null);
      setPairCodeInput("");
      setPairTargetBotId("");
      setPairBotId("");
      setPairDisplayName("");
      setPairProviderId("muse_ai");
      setPairEndpointUrl("");
      setCopiedCodeValue(null);
      setPairingOpen(false);
      resetRoomOpenState();
      setSelectedRoomId(null);
      setSelection({ kind: "paired", botId: paired.botId });
      setPairingNotice(`${trimmedName} 연결을 마쳤어요.`);
    } catch (err) {
      if (!mountedRef.current || pairSeqRef.current !== seq) return;
      setPairingError(formatExternalBotErrorKo(err));
    } finally {
      if (mountedRef.current && pairSeqRef.current === seq) {
        setPairingBusy(false);
      }
    }
  };

  const handleConfirmRevoke = async (botId: string) => {
    if (!onDisconnectBot || !canRevoke || anyActionBusy) return;
    resetRoomOpenState();
    const seq = ++revokeSeqRef.current;
    setLocalRevokingId(botId);
    setPairingError(null);
    setPairingNotice(null);
    try {
      await onDisconnectBot(botId);
      if (!mountedRef.current || revokeSeqRef.current !== seq) return;
      setConfirmDisconnectId(null);
    } catch (err) {
      if (!mountedRef.current || revokeSeqRef.current !== seq) return;
      setPairingError(formatExternalBotErrorKo(err));
    } finally {
      if (mountedRef.current && revokeSeqRef.current === seq) {
        setLocalRevokingId(null);
      }
    }
  };

  return (
    <div
      ref={panelMountRef}
      className="grid grid-cols-1 gap-6 lg:grid-cols-[minmax(0,1fr)_320px]"
      data-testid="connections-external-bots-panel"
    >
      <div className="flex min-w-0 flex-col gap-6">
        <div
          className="flex items-start justify-between gap-3 rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-3"
          data-testid="external-bot-security-banner"
        >
          <div className="flex min-w-0 items-start gap-3">
            <Lock className="mt-0.5 size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
            <div className="min-w-0">
              <p className="text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
                {securityTitle}
              </p>
              <p className="mt-0.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
                {EXTERNAL_BOT_SECURITY_BODY}
              </p>
            </div>
          </div>
          {onIssuePairingCode && onPairBot ? (
            <button
              type="button"
              disabled={!pairingAllowed || anyActionBusy}
              data-testid="external-bot-open-pairing-btn"
              onClick={() => {
                resetRoomOpenState();
                if (pairingOpen) {
                  closePairingPanel();
                } else {
                  setPairingOpen(true);
                  setPairingError(null);
                }
              }}
              className="inline-flex min-h-9 shrink-0 items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--action)] px-3 text-[length:var(--t-2xs)] font-semibold text-[var(--action-ink)] disabled:bg-[var(--s2)] disabled:text-[var(--fg3)]"
            >
              <Plus className="size-3.5" aria-hidden="true" />
              <span>연결 코드 발급</span>
            </button>
          ) : null}
        </div>

        {capabilitiesPending ? (
          <div
            data-testid="external-bots-capabilities-pending"
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-3 text-[length:var(--t-2xs)] text-[var(--fg3)]"
          >
            연결 가능 기능 상태를 확인하는 중이에요. 확인될 때까지 연결 변경을 잠시 멈춰요.
          </div>
        ) : null}

        {capabilitiesError ? (
          <div
            data-testid="external-bots-capabilities-error"
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-3 text-[length:var(--t-ui)] text-[var(--failed)]"
          >
            연결 가능 기능 상태를 확인하지 못했어요. 확인될 때까지 외부 봇 연결 변경을 멈춰요.
          </div>
        ) : null}

        {showPairingDisabledNotice ? (
          <div
            data-testid="external-bots-pairing-disabled-notice"
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-3 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
          >
            서버 정책상 외부 봇 연결 코드 발급이 지금은 꺼져 있어요. 서버에서 허용하면 새 봇을 연결할 수 있어요.
          </div>
        ) : null}

        {pairingNotice ? (
          <div
            data-testid="external-bot-pairing-notice"
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-2.5 text-[length:var(--t-ui)] text-[var(--fg2)]"
          >
            {pairingNotice}
          </div>
        ) : null}

        {pairingError ? (
          <div
            data-testid="external-bot-pairing-error"
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-2.5 text-[length:var(--t-ui)] text-[var(--failed)]"
          >
            {pairingError}
          </div>
        ) : null}

        {loadState === "loading" ? (
          <div
            data-testid="external-bots-loading"
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-4 text-[length:var(--t-2xs)] text-[var(--fg3)]"
          >
            외부 봇 연결 목록을 불러오는 중이에요…
          </div>
        ) : null}

        {loadState === "feature_disabled" ? (
          <div
            data-testid="external-bots-disabled"
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-4"
          >
            <p className="text-[length:var(--t-body)] font-medium text-[var(--fg)]">
              외부 봇 연결 기능이 꺼져 있어요
            </p>
            <p className="mt-1 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
              {loadMessage ?? "서버에서 외부 봇 연결 기능을 켜면 1회용 연결 코드를 발급할 수 있어요."}
            </p>
          </div>
        ) : null}

        {loadState === "owner_required" ? (
          <div
            data-testid="external-bots-owner-required"
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-4 text-[length:var(--t-2xs)] text-[var(--amb)]"
          >
            {loadMessage ?? "이 기기에서 직접 연 관리자 화면에서만 외부 봇을 관리할 수 있어요."}
          </div>
        ) : null}

        {loadState === "unavailable" ? (
          <div
            data-testid="external-bots-unavailable"
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-4 text-[length:var(--t-2xs)] text-[var(--fg3)]"
          >
            {loadMessage ?? "이 서버 버전에서는 외부 봇 연결 API를 아직 지원하지 않아요."}
          </div>
        ) : null}

        {loadState === "error" ? (
          <div
            data-testid="external-bots-error"
            className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-3"
          >
            <p className="text-[length:var(--t-ui)] text-[var(--failed)]">
              {loadMessage ?? "외부 봇 연결 목록을 불러오지 못했어요. 확인될 때까지 연결 변경을 멈춰요."}
            </p>
            {onRetryLoad ? (
              <button
                type="button"
                data-testid="external-bots-retry-btn"
                onClick={onRetryLoad}
                className="inline-flex min-h-8 items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] hover:bg-[var(--s3)] hover:text-[var(--fg)]"
              >
                <RefreshCw className="size-3.5" aria-hidden="true" />
                <span>다시 시도</span>
              </button>
            ) : null}
          </div>
        ) : null}

        {pairingOpen && pairingAllowed ? (
          <section
            data-testid="external-bot-pairing-section"
            className="flex flex-col gap-4 rounded-[var(--r-md)] bg-[var(--s1)] p-4"
          >
            <div className="flex items-center justify-between gap-2">
              <h3 className="text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
                새 외부 봇 연결
              </h3>
              <button
                type="button"
                aria-label="연결 창 닫기"
                disabled={anyActionBusy}
                data-testid="external-bot-close-pairing-btn"
                onClick={closePairingPanel}
                className="grid size-7 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-50"
              >
                <X className="size-4" aria-hidden="true" />
              </button>
            </div>

            <div className="flex flex-col gap-2 rounded-[var(--r-md)] bg-[var(--s2)] p-3">
              <label className="flex flex-col gap-1">
                <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                  다시 연결할 봇 ID (선택)
                </span>
                <input
                  type="text"
                  value={pairTargetBotId}
                  onChange={(event) => setPairTargetBotId(event.target.value)}
                  placeholder="기존 봇을 다시 연결할 때만 입력해요"
                  autoComplete="off"
                  data-testid="external-bot-target-id-input"
                  className="min-h-9 rounded-[var(--r-md)] bg-[var(--s1)] px-3 text-[length:var(--t-ui)] text-[var(--fg)] outline-none placeholder:text-[var(--fg3)]"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                  허용할 방 ID (쉼표로 구분, 비워도 돼요)
                </span>
                <input
                  type="text"
                  value={roomIdsInput}
                  onChange={(event) => setRoomIdsInput(event.target.value)}
                  placeholder="예: room-1, room-2"
                  data-testid="external-bot-room-ids-input"
                  className="min-h-9 rounded-[var(--r-md)] bg-[var(--s1)] px-3 text-[length:var(--t-ui)] text-[var(--fg)] outline-none placeholder:text-[var(--fg3)]"
                />
              </label>
              <div className="flex items-center justify-between gap-2">
                <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  코드는 한 번만 표시되며 브라우저에 저장하지 않아요.
                </span>
                <button
                  type="button"
                  disabled={anyActionBusy}
                  data-testid="external-bot-mint-code-btn"
                  onClick={() => void handleMintCode()}
                  className="min-h-8 shrink-0 rounded-[var(--r-md)] bg-[var(--action)] px-3 text-[length:var(--t-2xs)] font-semibold text-[var(--action-ink)] disabled:opacity-50"
                >
                  {minting ? "발급 중…" : "코드 발급"}
                </button>
              </div>
              {issuedCode ? (
                <div className="mt-1 flex flex-col gap-1.5 rounded-[var(--r-md)] bg-[var(--s1)] px-3 py-2.5">
                  <div className="flex items-center justify-between gap-2">
                    <code
                      data-testid="external-bot-issued-code"
                      className="min-w-0 truncate font-mono text-[length:var(--t-2xs)] text-[var(--fg)]"
                    >
                      {issuedCode.code}
                    </code>
                    <button
                      type="button"
                      disabled={codeExpired}
                      data-testid="external-bot-copy-code-btn"
                      onClick={handleCopyCode}
                      className="inline-flex min-h-7 shrink-0 items-center gap-1 rounded-[var(--r-sm)] bg-[var(--s2)] px-2 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] hover:text-[var(--fg)] disabled:opacity-50"
                    >
                      {copiedCode ? (
                        <Check className="size-3" aria-hidden="true" />
                      ) : (
                        <Copy className="size-3" aria-hidden="true" />
                      )}
                      <span>{copiedCode ? "복사됨" : "복사"}</span>
                    </button>
                  </div>
                  <p
                    data-testid="external-bot-code-expiry"
                    className={cn(
                      "text-[length:var(--t-2xs)]",
                      codeExpired ? "text-[var(--failed)]" : "text-[var(--fg3)]",
                    )}
                  >
                    {formatRemainingCountdown(issuedCode.expiresAtMs, nowMs)}
                  </p>
                </div>
              ) : null}
            </div>

            <form className="flex flex-col gap-3" onSubmit={(event) => void handlePairSubmit(event)}>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <label className="flex flex-col gap-1">
                  <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                    봇 ID
                  </span>
                  <input
                    type="text"
                    value={pairBotId}
                    onChange={(event) => setPairBotId(event.target.value)}
                    placeholder="예: muse-helper"
                    autoComplete="off"
                    data-testid="external-bot-pair-id-input"
                    className="min-h-9 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-ui)] text-[var(--fg)] outline-none placeholder:text-[var(--fg3)]"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                    봇 이름
                  </span>
                  <input
                    type="text"
                    value={pairDisplayName}
                    onChange={(event) => setPairDisplayName(event.target.value)}
                    placeholder="예: 뮤즈봇"
                    autoComplete="off"
                    data-testid="external-bot-pair-name-input"
                    className="min-h-9 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-ui)] text-[var(--fg)] outline-none placeholder:text-[var(--fg3)]"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                    역할
                  </span>
                  <input
                    type="text"
                    value={pairRole}
                    onChange={(event) => setPairRole(event.target.value)}
                    placeholder="예: 글쓰기 보조"
                    autoComplete="off"
                    data-testid="external-bot-pair-role-input"
                    className="min-h-9 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-ui)] text-[var(--fg)] outline-none placeholder:text-[var(--fg3)]"
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                    제공 서비스
                  </span>
                  <select
                    value={pairProviderId}
                    onChange={(event) => setPairProviderId(event.target.value)}
                    data-testid="external-bot-pair-provider-select"
                    className="min-h-9 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-ui)] text-[var(--fg)] outline-none"
                  >
                    <option value="muse_ai">뮤즈 스튜디오</option>
                    <option value="pickle">피클</option>
                    <option value="external_paired">외부 연결</option>
                    {pairProviderId !== "muse_ai" &&
                    pairProviderId !== "pickle" &&
                    pairProviderId !== "external_paired" ? (
                      <option value={pairProviderId}>{pairProviderId}</option>
                    ) : null}
                  </select>
                </label>
              </div>
              <label className="flex flex-col gap-1">
                <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                  연결 주소 (선택)
                </span>
                <input
                  type="url"
                  value={pairEndpointUrl}
                  onChange={(event) => setPairEndpointUrl(event.target.value)}
                  placeholder="https://example.com/bot"
                  autoComplete="off"
                  data-testid="external-bot-pair-endpoint-input"
                  className="min-h-9 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-ui)] text-[var(--fg)] outline-none placeholder:text-[var(--fg3)]"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                  1회용 연결 코드
                </span>
                <input
                  type="text"
                  value={pairCodeInput}
                  onChange={(event) => setPairCodeInput(event.target.value)}
                  placeholder="발급받은 코드를 붙여 넣어 주세요"
                  autoComplete="off"
                  data-testid="external-bot-pair-code-input"
                  className="min-h-9 rounded-[var(--r-md)] bg-[var(--s2)] px-3 font-mono text-[length:var(--t-2xs)] text-[var(--fg)] outline-none placeholder:text-[var(--fg3)]"
                />
              </label>
              <div className="flex items-center justify-end gap-2">
                <button
                  type="button"
                  disabled={anyActionBusy}
                  data-testid="external-bot-cancel-pairing-btn"
                  onClick={closePairingPanel}
                  className="min-h-9 rounded-[var(--r-md)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg3)] hover:text-[var(--fg)] disabled:opacity-50"
                >
                  취소
                </button>
                <button
                  type="submit"
                  disabled={anyActionBusy || isSubmittedCodeExpired}
                  data-testid="external-bot-pair-submit-btn"
                  className="min-h-9 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] disabled:bg-[var(--s2)] disabled:text-[var(--fg3)]"
                >
                  {pairingBusy ? "연결 중…" : "봇 연결"}
                </button>
              </div>
            </form>
          </section>
        ) : null}

        {filteredPaired.length > 0 ? (
          <section className="flex flex-col gap-1" data-testid="external-bots-paired-section">
            <h3 className="px-2 pb-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
              연결된 외부 봇 {filteredPaired.length}
            </h3>
            <div className="flex flex-col divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-md)] bg-[var(--s1)]">
              {filteredPaired.map((bot) => {
                const meta = externalBotStatusMeta(bot.status, bot.retryAfterMs);
                const selected = selectedPaired?.botId === bot.botId;
                return (
                  <button
                    key={bot.botId}
                    type="button"
                    data-testid={`external-bot-row-${bot.botId}`}
                    aria-current={selected ? "true" : undefined}
                    onClick={() => {
                      setConfirmDisconnectId(null);
                      resetRoomOpenState();
                      setSelectedRoomId(null);
                      setSelection({ kind: "paired", botId: bot.botId });
                    }}
                    className={cn(
                      "flex min-h-14 w-full items-center gap-3 px-4 py-3 text-left transition-colors outline-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)]",
                      selected ? "bg-[var(--s2)]" : "hover:bg-[var(--hov)]",
                    )}
                  >
                    <span className="grid size-8 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--s3)] text-[var(--fg2)]">
                      <Bot className="size-4" aria-hidden="true" />
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                        {bot.displayName}
                      </span>
                      <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        {bot.summary} · 방 {bot.rooms.length}개
                      </span>
                    </span>
                    <span
                      data-testid={`external-bot-status-${bot.botId}`}
                      className={cn(
                        "shrink-0 rounded-[var(--r-pill)] bg-[var(--s2)] px-2.5 py-0.5 text-[length:var(--t-2xs)] font-medium",
                        statusToneClass(meta.tone),
                      )}
                    >
                      {meta.shortLabel}
                    </span>
                  </button>
                );
              })}
            </div>
          </section>
        ) : !query && (loadState === "ok" || loadState === "idle") ? (
          <section
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-4"
            data-testid="external-bots-empty"
          >
            <p className="text-[length:var(--t-body)] font-medium text-[var(--fg)]">
              아직 연결된 외부 봇이 없어요
            </p>
            <p className="mt-1 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
              {pairingAllowed
                ? "위에서 1회용 연결 코드를 발급해 안전하게 추가할 수 있어요."
                : "외부 봇 연결 기능이 열리면 1회용 연결 코드로 안전하게 추가할 수 있어요."}
            </p>
          </section>
        ) : null}

        <section className="flex flex-col gap-1" data-testid="external-bots-catalog-section">
          <h3 className="px-2 pb-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
            더 연결하기
          </h3>
          {filteredCatalog.length > 0 ? (
            <div className="flex flex-col divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-md)] bg-[var(--s1)]">
              {filteredCatalog.map((item) => {
                const selected = selectedCatalog?.id === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    data-testid={`external-bot-catalog-${item.id}`}
                    aria-current={selected ? "true" : undefined}
                    onClick={() => {
                      setConfirmDisconnectId(null);
                      resetRoomOpenState();
                      setSelectedRoomId(null);
                      setSelection({ kind: "catalog", id: item.id });
                    }}
                    className={cn(
                      "flex min-h-14 w-full items-center gap-3 px-4 py-3 text-left transition-colors outline-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)]",
                      selected ? "bg-[var(--s2)]" : "hover:bg-[var(--hov)]",
                    )}
                  >
                    <span className="grid size-8 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--s3)] text-[var(--fg2)]">
                      <Bot className="size-4" aria-hidden="true" />
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                        {item.displayName}
                      </span>
                      <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        {item.summary}
                      </span>
                    </span>
                    <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {item.statusLabel}
                    </span>
                  </button>
                );
              })}
            </div>
          ) : (
            <p className="px-2 py-3 text-[length:var(--t-2xs)] text-[var(--fg3)]">
              찾는 외부 봇이 없어요.
            </p>
          )}
        </section>
      </div>

      {selectedPaired ? (
        <aside
          aria-label={selectedPaired.displayName}
          data-testid="external-bot-detail-panel"
          className="flex h-fit flex-col gap-5 rounded-[var(--r-lg)] bg-[var(--s1)] p-5"
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2.5">
              <span className="grid size-7 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--s3)] text-[var(--fg2)]">
                <Bot className="size-3.5" aria-hidden="true" />
              </span>
              <h4 className="truncate text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
                {selectedPaired.displayName}
              </h4>
            </div>
            <button
              type="button"
              aria-label="상세 닫기"
              onClick={() => {
                resetRoomOpenState();
                setSelection("closed");
              }}
              className="grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
            >
              <X className="size-4" aria-hidden="true" />
            </button>
          </div>

          {(() => {
            const meta = externalBotStatusMeta(selectedPaired.status, selectedPaired.retryAfterMs);
            return (
              <>
                <dl className="grid grid-cols-[72px_minmax(0,1fr)] gap-x-3 gap-y-2 text-[length:var(--t-ui)]">
                  <dt className="text-[var(--fg3)]">상태</dt>
                  <dd className={cn("font-medium", statusToneClass(meta.tone))}>{meta.label}</dd>
                  <dt className="text-[var(--fg3)]">제공 서비스</dt>
                  <dd className="text-[var(--fg)]">{selectedPaired.providerLabel}</dd>
                  <dt className="text-[var(--fg3)]">권한</dt>
                  <dd className="text-[var(--fg)]">{securityTitle}</dd>
                  {selectedPaired.lastActiveLabel ? (
                    <>
                      <dt className="text-[var(--fg3)]">최근 대화</dt>
                      <dd className="text-[var(--fg)]">{selectedPaired.lastActiveLabel}</dd>
                    </>
                  ) : null}
                </dl>

                {meta.guidance ? (
                  <p className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]">
                    {meta.guidance}
                  </p>
                ) : null}
              </>
            );
          })()}

          <div className="flex flex-col gap-2">
            <h5 className="text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
              참여 중인 방 {selectedPaired.rooms.length}
            </h5>
            {selectedPaired.rooms.length > 0 ? (
              <div className="flex flex-col gap-1">
                {(() => {
                  const roomNameCounts = new Map<string, number>();
                  for (const item of selectedPaired.rooms) {
                    roomNameCounts.set(item.name, (roomNameCounts.get(item.name) ?? 0) + 1);
                  }
                  return selectedPaired.rooms.map((room) => {
                    const isMulti = selectedPaired.rooms.length > 1;
                    const isSelected = selectedRoom?.roomId === room.roomId;
                    const hasDuplicateName =
                      (roomNameCounts.get(room.name) ?? 0) > 1 && room.name !== room.roomId;
                    const roomLabel = hasDuplicateName ? `${room.name} (${room.roomId})` : room.name;
                    const roomStatusLabel = room.active ? "열림" : "쉼";
                    if (isMulti) {
                      return (
                        <button
                          key={room.roomId}
                          type="button"
                          aria-pressed={isSelected}
                          aria-label={`${roomLabel} · ${roomStatusLabel}`}
                          title={hasDuplicateName ? roomLabel : undefined}
                          data-testid={`external-bot-room-option-${room.roomId}`}
                          onClick={() => {
                            resetRoomOpenState();
                            setSelectedRoomId(room.roomId);
                          }}
                          className={cn(
                            "flex min-h-9 w-full items-center gap-2.5 rounded-[var(--r-md)] border px-3 py-2 text-left text-[length:var(--t-ui)] transition-colors outline-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)]",
                            isSelected
                              ? "border-[var(--fg3)] bg-[var(--s3)] text-[var(--fg)]"
                              : "border-transparent bg-[var(--s2)] text-[var(--fg)] hover:bg-[var(--hov)]",
                          )}
                        >
                          {room.kind === "direct" ? (
                            <MessageSquare className="size-3.5 shrink-0 text-[var(--fg3)]" />
                          ) : (
                            <Users className="size-3.5 shrink-0 text-[var(--fg3)]" />
                          )}
                          <span className="min-w-0 flex-1">
                            <span className="block truncate">{room.name}</span>
                            {hasDuplicateName ? (
                              <span className="block truncate font-mono text-[length:var(--t-2xs)] text-[var(--fg3)]">
                                {room.roomId}
                              </span>
                            ) : null}
                          </span>
                          {isSelected ? (
                            <Check className="size-3.5 shrink-0 text-[var(--fg)]" aria-hidden="true" />
                          ) : null}
                          <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                            {roomStatusLabel}
                          </span>
                        </button>
                      );
                    }
                    return (
                      <div
                        key={room.roomId}
                        className="flex items-center gap-2.5 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2 text-[length:var(--t-ui)]"
                      >
                        {room.kind === "direct" ? (
                          <MessageSquare className="size-3.5 shrink-0 text-[var(--fg3)]" />
                        ) : (
                          <Users className="size-3.5 shrink-0 text-[var(--fg3)]" />
                        )}
                        <span className="min-w-0 flex-1 truncate text-[var(--fg)]">
                          {room.name}
                        </span>
                        <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                          {roomStatusLabel}
                        </span>
                      </div>
                    );
                  });
                })()}
                {selectedPaired.rooms.length > 1 ? (
                  <p className="pt-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                    열 대화를 선택한 뒤 대화 열기를 눌러 주세요.
                  </p>
                ) : null}
              </div>
            ) : (
              <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                아직 참여 중인 방이 없어요.
              </p>
            )}
            <p className="text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
              {EXTERNAL_BOT_ROOM_BEHAVIOR_COPY}
            </p>
          </div>

          {onDisconnectBot &&
          selectedPaired.status !== "disconnected" &&
          confirmDisconnectId === selectedPaired.botId ? (
            <div
              role="alertdialog"
              aria-label="외부 봇 연결 끊기 확인"
              data-testid="external-bot-disconnect-confirm-panel"
              className="flex flex-col gap-2 rounded-[var(--r-md)] bg-[var(--s2)] p-3"
            >
              <p className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
                이 외부 봇의 연결을 바로 끊을까요?
              </p>
              <div className="flex items-center justify-end gap-2">
                <button
                  type="button"
                  disabled={anyActionBusy}
                  onClick={() => setConfirmDisconnectId(null)}
                  className="min-h-8 rounded-[var(--r-md)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)] hover:text-[var(--fg)] disabled:opacity-50"
                >
                  취소
                </button>
                <button
                  type="button"
                  disabled={!canRevoke || anyActionBusy}
                  data-testid="external-bot-disconnect-confirm"
                  onClick={() => void handleConfirmRevoke(selectedPaired.botId)}
                  className="min-h-8 rounded-[var(--r-md)] bg-[var(--action)] px-3 text-[length:var(--t-2xs)] font-semibold text-[var(--action-ink)] disabled:opacity-50"
                >
                  {activeRevokingId === selectedPaired.botId ? "끊는 중…" : "연결 끊기"}
                </button>
              </div>
            </div>
          ) : (
            <div className="flex flex-col gap-2 border-t border-[var(--line)] pt-4">
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  data-testid="external-bot-open-room-btn"
                  aria-describedby={openRoomMessage ? openRoomMessageId : undefined}
                  disabled={Boolean(openRoomBlockedReason) || anyActionBusy || checkingRoomId !== null}
                  onClick={() => void handleOpenSelectedRoom()}
                  className="min-h-9 flex-1 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] disabled:bg-[var(--s2)] disabled:text-[var(--fg3)]"
                >
                  {checkingRoomId !== null ? "확인 중…" : "대화 열기"}
                </button>
                {onIssuePairingCode &&
                onPairBot &&
                selectedPaired.status === "disconnected" ? (
                  <button
                    type="button"
                    disabled={!pairingAllowed || anyActionBusy}
                    data-testid="external-bot-reconnect-btn"
                    onClick={() => openReconnectPairing(selectedPaired)}
                    className="min-h-9 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:bg-[var(--s3)] hover:text-[var(--fg)] disabled:opacity-50"
                  >
                    다시 연결
                  </button>
                ) : null}
                {onDisconnectBot && selectedPaired.status !== "disconnected" ? (
                  <button
                    type="button"
                    disabled={!canRevoke || anyActionBusy}
                    data-testid="external-bot-disconnect-btn"
                    onClick={() => {
                      resetRoomOpenState();
                      setConfirmDisconnectId(selectedPaired.botId);
                    }}
                    className="min-h-9 rounded-[var(--r-md)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-50"
                  >
                    연결 끊기
                  </button>
                ) : null}
              </div>
              {openRoomMessage ? (
                <p
                  id={openRoomMessageId}
                  role={openRoomBlockedReason ? "status" : "alert"}
                  data-testid={
                    openRoomBlockedReason
                      ? "external-bot-open-room-reason"
                      : "external-bot-open-room-error"
                  }
                  className={cn(
                    "text-[length:var(--t-2xs)] leading-relaxed",
                    openRoomBlockedReason ? "text-[var(--fg3)]" : "text-[var(--failed)]",
                  )}
                >
                  {openRoomMessage}
                </p>
              ) : null}
            </div>
          )}
        </aside>
      ) : selectedCatalog ? (
        <aside
          aria-label={selectedCatalog.displayName}
          data-testid="external-bot-detail-panel"
          className="flex h-fit flex-col gap-5 rounded-[var(--r-lg)] bg-[var(--s1)] p-5"
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2.5">
              <span className="grid size-7 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--s3)] text-[var(--fg2)]">
                <Bot className="size-3.5" aria-hidden="true" />
              </span>
              <h4 className="truncate text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
                {selectedCatalog.displayName}
              </h4>
            </div>
            <button
              type="button"
              aria-label="상세 닫기"
              onClick={() => {
                resetRoomOpenState();
                setSelection("closed");
              }}
              className="grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
            >
              <X className="size-4" aria-hidden="true" />
            </button>
          </div>
          <dl className="grid grid-cols-[72px_minmax(0,1fr)] gap-x-3 gap-y-2 text-[length:var(--t-ui)]">
            <dt className="text-[var(--fg3)]">상태</dt>
            <dd className="text-[var(--fg2)]">{selectedCatalog.statusLabel}</dd>
            <dt className="text-[var(--fg3)]">제공 서비스</dt>
            <dd className="text-[var(--fg)]">{selectedCatalog.providerLabel}</dd>
            <dt className="text-[var(--fg3)]">권한</dt>
            <dd className="text-[var(--fg)]">{securityTitle}</dd>
          </dl>
          <p className="text-[length:var(--t-ui)] leading-relaxed text-[var(--fg2)]">
            {selectedCatalog.summary}
          </p>
          <p className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
            {EXTERNAL_BOT_ROOM_BEHAVIOR_COPY}
          </p>
        </aside>
      ) : null}
    </div>
  );
}

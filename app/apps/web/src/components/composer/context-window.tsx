import type {
  Session,
  SessionCompactionPolicy,
  SessionIdleCompaction,
  UpdateSessionRequest,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ChevronDown, FoldVertical } from "lucide-react";
import { type ReactNode, useId, useState } from "react";
import { toast } from "sonner";
import { Button, Input } from "@/components/ui/design-system";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { usageKeys } from "@/components/usage/api";
import {
  SessionCostText,
  SessionTotalTokensText,
  useLiveSessionUsage,
} from "@/components/usage/session-cost";
import { useClient } from "@/lib/api";
import {
  COMPACTION_SETTINGS_ANCHOR,
  COMPACTION_THRESHOLD_MAX,
  COMPACTION_THRESHOLD_MIN,
  formatCompactionThresholdError,
  parseCompactionPercent,
  useCompactSession,
} from "@/lib/compact-session";
import { compact } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useTranscriptsStore } from "@/stores/transcripts";
import { ComposerToolsMenu, type ComposerToolsOverflow } from "./composer-frame";

function CompactNow({ session }: { session: Session }) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const [open, setOpen] = useState(false);
  const reasonId = useId();
  const action = useCompactSession(session);
  if (!action.supported) return null;
  const info =
    session.status === "running"
      ? isKo
        ? "실행 중인 답변을 멈추고 문맥을 압축해요. 대기 중인 메시지는 지우지 않고 압축이 끝나면 차례로 보내요."
        : "Stop the running turn and compact the conversation. Waiting messages stay queued and go out in order after compaction."
      : session.status === "queued"
        ? isKo
          ? "대기 중인 메시지는 지우지 않고 그대로 둬요. 압축을 마쳐도 바로 보내지 않아요."
          : "Compact the conversation while keeping waiting messages as they are. Compaction does not send them."
        : isKo
          ? "다음 답변부터 대화 문맥을 다시 구성합니다. 필요한 세부 내용은 다시 알려 주세요."
          : "Rebuild the conversation context for the next reply. You may need to repeat details from the original messages.";
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button
          size="xs"
          variant="outline"
          disabled={action.blocked !== null}
          aria-describedby={action.blocked ? reasonId : undefined}
          title={action.blocked ?? info}
          data-testid="compact-now"
          className="pointer-coarse:min-h-[var(--sz-control-lg)]"
        >
          <FoldVertical />{" "}
          {action.pending
            ? isKo
              ? "압축 요청 중…"
              : "Requesting…"
            : isKo
              ? "지금 압축"
              : "Compact now"}
        </Button>
      </DialogTrigger>
      {action.blocked && (
        <p id={reasonId} className="basis-full text-2xs text-muted-foreground">
          {action.blocked}
        </p>
      )}
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {isKo ? "이 대화의 문맥을 압축할까요?" : "Compact this conversation?"}
          </DialogTitle>
          <DialogDescription>{info}</DialogDescription>
        </DialogHeader>
        {action.blocked && <p role="status">{action.blocked}</p>}
        <DialogFooter>
          <Button type="button" variant="outline" onClick={() => setOpen(false)}>
            {t("ambient.cancel")}
          </Button>
          <Button
            type="button"
            disabled={action.blocked !== null}
            onClick={() => {
              if (action.blocked !== null) return;
              setOpen(false);
              action.compact();
            }}
          >
            {isKo ? "지금 압축" : "Confirm compaction"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function compactionSourceLabel(compaction: SessionCompactionPolicy, isKo: boolean): string {
  switch (compaction.source) {
    case "session_override":
      return isKo ? "세션 설정" : "Session override";
    case "session_provider_delegation":
      return isKo ? "세션 설정 · 프로바이더 위임" : "Session override · Provider default";
    case "user_setting":
      return isKo ? "전역 설정 상속" : "Inherited from global";
    case "provider_default":
      return isKo ? "프로바이더 기본 위임" : "Provider default";
    case "desk_bot_window": {
      const keep = compaction.recentMessagesWindow ?? 20;
      return isKo
        ? `Desk 직접 요약 (최근 ${keep}개 유지)`
        : `Desk direct summary (last ${keep} messages)`;
    }
    case "desk_bot_threshold":
      return isKo ? "Desk 봇 문맥 임계값" : "Desk bot context threshold";
  }
}

function compactionCountsText(compaction: SessionCompactionPolicy, isKo: boolean): string {
  if (compaction.countStatus === "unknown") {
    return isKo
      ? "압축 횟수 · 미확인 (과거 요약 미기록)"
      : "Compactions · Unknown (prior summaries unrecorded)";
  }
  if (compaction.owner === "desk") {
    const deskCount = compaction.deskCompactCount ?? compaction.autoCompactCount;
    const providerCount = compaction.providerCompactCount ?? 0;
    const partialSuffix =
      compaction.countStatus === "partial" ? (isKo ? " · 이전 미기록" : " · prior unrecorded") : "";
    return isKo
      ? `압축 횟수 · Desk ${deskCount} · 프로바이더 ${providerCount} · 합계 ${compaction.totalCompactCount}${partialSuffix}`
      : `Compactions · Desk ${deskCount} · Provider ${providerCount} · Total ${compaction.totalCompactCount}${partialSuffix}`;
  }
  return isKo
    ? `압축 횟수 · 자동 ${compaction.autoCompactCount} · 수동 ${compaction.manualCompactCount} · 합계 ${compaction.totalCompactCount}`
    : `Compactions · Auto ${compaction.autoCompactCount} · Manual ${compaction.manualCompactCount} · Total ${compaction.totalCompactCount}`;
}

function SessionCompactionControls({
  session,
  compaction,
}: {
  session: Session;
  compaction: SessionCompactionPolicy;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const serverThreshold =
    compaction.thresholdPercent !== null ? String(compaction.thresholdPercent) : "50";
  const [draftState, setDraftState] = useState<{ base: string; value: string }>({
    base: serverThreshold,
    value: serverThreshold,
  });
  const draftPct = draftState.base === serverThreshold ? draftState.value : serverThreshold;

  const updatePolicy = useMutation({
    mutationFn: (patch: UpdateSessionRequest) => client.updateSession(session.id, patch),
    onSuccess: async () => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: usageKeys.session(session.id) }),
        queryClient.invalidateQueries({ queryKey: ["snapshot"] }),
      ]);
    },
    onError: (err) => {
      toast.error(isKo ? "압축 정책을 저장하지 못했습니다" : "Could not update compaction policy", {
        description:
          formatCompactionThresholdError(err, lang) ??
          (err instanceof Error ? err.message : String(err)),
      });
    },
  });

  const parsedPct = parseCompactionPercent(
    draftPct,
    COMPACTION_THRESHOLD_MIN,
    COMPACTION_THRESHOLD_MAX,
  );
  const validPct = parsedPct !== null;
  const hasSessionOverride =
    compaction.source === "session_override" || compaction.source === "session_provider_delegation";

  return (
    <div
      data-testid="session-compaction-controls"
      className="flex flex-wrap items-center gap-(--s1_5u) pt-(--s1u)"
    >
      <Input
        type="number"
        min={COMPACTION_THRESHOLD_MIN}
        max={COMPACTION_THRESHOLD_MAX}
        step={1}
        aria-label={isKo ? "세션 자동 압축 임계값(%)" : "Session auto-compact threshold (%)"}
        data-testid="compaction-threshold-input"
        value={draftPct}
        onChange={(e) => setDraftState({ base: serverThreshold, value: e.target.value })}
        disabled={updatePolicy.isPending}
        className="h-7 w-16 px-(--s2u) py-0 text-2xs tabular-nums md:text-2xs pointer-coarse:min-h-[var(--sz-control-lg)]"
      />
      <Button
        type="button"
        size="xs"
        variant="outline"
        data-testid="compaction-apply-custom"
        disabled={!validPct || updatePolicy.isPending}
        className="pointer-coarse:min-h-[var(--sz-control-lg)]"
        onClick={() => {
          if (parsedPct === null) return;
          updatePolicy.mutate({
            autoCompactMode: "custom",
            autoCompactThresholdPercent: parsedPct,
          });
        }}
      >
        {isKo ? "임계값 적용" : "Set %"}
      </Button>
      <Button
        type="button"
        size="xs"
        variant="ghost"
        data-testid="compaction-delegate-provider"
        disabled={updatePolicy.isPending || compaction.source === "session_provider_delegation"}
        className="pointer-coarse:min-h-[var(--sz-control-lg)]"
        onClick={() => updatePolicy.mutate({ autoCompactMode: "provider" })}
      >
        {isKo ? "프로바이더 위임" : "Provider"}
      </Button>
      <Button
        type="button"
        size="xs"
        variant="ghost"
        data-testid="compaction-release-override"
        disabled={updatePolicy.isPending || !hasSessionOverride}
        className="pointer-coarse:min-h-[var(--sz-control-lg)]"
        onClick={() => updatePolicy.mutate({ autoCompactMode: "inherit" })}
      >
        {isKo ? "해제" : "Release"}
      </Button>
    </div>
  );
}

export type ContextSource =
  | { session: Session }
  | {
      usageSessionId: `bot:${string}` | `room:${string}`;
      refreshKey: string;
      conversationId?: string | null;
    };

function useContextReading(source: ContextSource) {
  const sessionId = "session" in source ? source.session.id : source.usageSessionId;
  const conversationId = "session" in source ? undefined : source.conversationId;
  const refreshKey =
    "session" in source ? `${source.session.model}:${source.session.status}` : source.refreshKey;
  const liveUsage = useTranscriptsStore((s) => s.byId[sessionId]?.usage ?? null);
  const {
    data: sessionUsage,
    refetch,
    isRefetchError,
  } = useLiveSessionUsage(sessionId, refreshKey, conversationId);
  const restContext = sessionUsage?.contextUsage;
  const restObserved = restContext?.usageStatus === "observed" && restContext.usedTokens !== null;
  const used =
    liveUsage?.contextTokens ?? (restObserved ? (restContext.usedTokens ?? undefined) : undefined);
  const restWindow =
    restContext?.contextWindowTokens && restContext.contextWindowTokens > 0
      ? restContext.contextWindowTokens
      : undefined;
  const size = restWindow ?? liveUsage?.contextWindow;
  const hasObservedUsage = used !== undefined;
  const rawPct =
    hasObservedUsage && size
      ? liveUsage?.contextTokens === undefined &&
        restContext?.usedPercent !== null &&
        restContext?.usedPercent !== undefined
        ? restContext.usedPercent
        : (used / size) * 100
      : null;
  const pct = rawPct !== null ? Math.min(100, rawPct) : null;
  const pctLabel = rawPct !== null ? `${Math.round(rawPct)}%` : null;
  const reading =
    !hasObservedUsage && size === undefined
      ? "—"
      : `${hasObservedUsage ? compact(used) : "—"} / ${size ? compact(size) : "—"} tokens${pctLabel !== null ? ` · ${pctLabel}` : ""}`;
  return {
    sessionId,
    conversationId,
    session: "session" in source ? source.session : undefined,
    refetch,
    isRefetchError,
    contextStale: sessionUsage?.contextStale === true,
    hasObservedUsage,
    pct,
    pctLabel,
    reading,
    sessionUsage,
    compaction: restContext?.compaction,
  };
}

function ContextGaugeIcon({
  pct,
  previous,
  hasObservedUsage,
}: {
  pct: number | null;
  previous: boolean;
  hasObservedUsage: boolean;
}) {
  return (
    <svg
      viewBox="0 0 20 20"
      aria-hidden="true"
      className="size-[var(--sz-icon-lg)]"
      fill="none"
      strokeWidth="2.5"
    >
      <circle cx="10" cy="10" r="7.5" stroke="var(--line-2)" />
      {previous ? (
        <path d="M10 6v5m0 2v1" stroke="currentColor" strokeWidth="2" />
      ) : !hasObservedUsage ? (
        <path d="M7 10h6" stroke="currentColor" strokeWidth="2" />
      ) : null}
      {pct !== null && (
        <circle
          cx="10"
          cy="10"
          r="7.5"
          stroke="var(--ring)"
          pathLength="100"
          strokeDasharray={`${pct} 100`}
          transform="rotate(-90 10 10)"
        />
      )}
    </svg>
  );
}

function contextSummary(usage: ReturnType<typeof useContextReading>, lang: string) {
  const label = lang === "ko" ? "컨텍스트" : "Context";
  const previous = usage.contextStale || usage.isRefetchError;
  const description = previous
    ? `${label} ${usage.reading} · ${lang === "ko" ? "이전 사용량" : "Previous usage"}`
    : `${label} ${usage.reading}`;
  return { label, previous, description };
}

export function ComposerContextToolsButton({
  source,
  onAttach,
  disabled,
  overflow,
  recording = false,
  items,
  "data-testid": testId,
}: {
  source: ContextSource;
  onAttach: () => void;
  disabled?: boolean;
  overflow?: ComposerToolsOverflow;
  recording?: boolean;
  items?: ReactNode;
  "data-testid"?: string;
}) {
  const { lang } = useI18n();
  const usage = useContextReading(source);
  if (recording) return null;
  const hasContext = Boolean(usage.session || usage.sessionUsage?.contextUsage);
  const { label, previous, description } = contextSummary(usage, lang);
  return (
    <ComposerToolsMenu
      data-testid={testId}
      alwaysMenu
      disabled={disabled}
      onAttach={onAttach}
      overflow={overflow}
      items={items}
      context={
        hasContext
          ? {
              label,
              description,
              pctLabel: usage.pctLabel,
              icon: (
                <ContextGaugeIcon
                  pct={usage.pct}
                  previous={previous}
                  hasObservedUsage={usage.hasObservedUsage}
                />
              ),
              content: <ContextPanel usage={usage} />,
              onOpen: !usage.session ? () => void usage.refetch() : undefined,
            }
          : undefined
      }
    />
  );
}

export function ContextWindow({ session }: { session: Session }) {
  const usage = useContextReading({ session });
  return <ContextPanel usage={usage} />;
}

function idleCompactionText(idle: SessionIdleCompaction, isKo: boolean): string {
  const base = isKo
    ? `쉬는 대화 미리 압축 · ${idle.minUsedPercent}% 이상 · ${idle.idleCompactCount}회`
    : `Compact idle conversations early · from ${idle.minUsedPercent}% · ${idle.idleCompactCount} times`;
  if (idle.wouldTrigger !== true) return base;
  return isKo
    ? `${base} · 다음 메시지를 보낼 때 먼저 압축`
    : `${base} · compacts before your next message`;
}

function ContextPanel({ usage }: { usage: ReturnType<typeof useContextReading> }) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const {
    session,
    sessionId,
    conversationId,
    hasObservedUsage,
    pct,
    reading,
    sessionUsage,
    compaction,
  } = usage;
  const thresholdPercent = compaction?.thresholdPercent ?? null;
  const thresholdTokens = compaction?.thresholdTokens ?? null;
  const hasCumulativeTotals =
    sessionUsage !== undefined &&
    sessionUsage.totals.turns > 0 &&
    sessionUsage.totals.usageStatus !== "no_data";
  return (
    <section className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h3 className="text-2xs font-medium tracking-wider text-muted-foreground uppercase">
          {isKo ? "대화 문맥" : "Context window"}
        </h3>
        {session && <CompactNow key={session.id} session={session} />}
      </div>
      {usage.isRefetchError ? (
        <p role="status" className="text-2xs text-muted-foreground">
          {isKo
            ? "새로고침하지 못해 이전 사용량을 표시합니다."
            : "Could not refresh. Showing previous usage."}
        </p>
      ) : usage.contextStale ? (
        <p role="status" className="text-2xs text-muted-foreground">
          {isKo
            ? "컨텍스트 사용량을 갱신하지 못해 마지막 값을 표시합니다."
            : "Showing the last reported context usage."}
        </p>
      ) : null}
      {pct !== null && (
        <div className="h-1.5 overflow-hidden rounded-full bg-[var(--sunk,var(--muted))]">
          <div
            className="h-full rounded-full bg-primary transition-all"
            style={{
              width: `${pct}%`,
              background: "var(--ring)",
            }}
          />
        </div>
      )}
      <div className="flex justify-between gap-3 text-2xs text-muted-foreground tabular-nums">
        <span
          data-testid="context-window-reading"
          data-usage-status={hasObservedUsage ? "observed" : "unknown"}
          title={
            pct === null
              ? isKo
                ? "제공자가 사용량을 아직 알려주지 않았습니다"
                : "Not reported by the provider yet"
              : undefined
          }
        >
          {reading}
        </span>
        <SessionCostText sessionId={sessionId} conversationId={conversationId} />
      </div>
      {!session && hasObservedUsage && sessionUsage?.contextUsage?.remainingTokens != null && (
        <div className="flex justify-between gap-3 text-2xs text-muted-foreground tabular-nums">
          <span>{isKo ? "남은 토큰" : "Remaining tokens"}</span>
          <span>{compact(sessionUsage.contextUsage.remainingTokens)}</span>
        </div>
      )}
      {hasCumulativeTotals && (
        <div className="flex items-center justify-between gap-(--s3u) text-3xs text-muted-foreground tabular-nums">
          <span>{isKo ? "누적 토큰" : "Cumulative total"}</span>
          <SessionTotalTokensText sessionId={sessionId} conversationId={conversationId} />
        </div>
      )}
      {session && (
        <Link
          to="/settings/$section"
          params={{ section: "general" }}
          hash={COMPACTION_SETTINGS_ANCHOR}
          data-testid="open-compaction-settings"
          className="inline-flex items-center text-2xs text-primary hover:underline pointer-coarse:min-h-[var(--sz-control-lg)]"
        >
          {isKo ? "압축 설정 열기" : "Open compaction settings"}
        </Link>
      )}
      {compaction && (session || compaction.owner === "desk") && (
        <div className="space-y-(--s1u) pt-(--s0_5u)">
          {thresholdPercent !== null ? (
            <div
              data-testid="context-compaction-policy"
              data-compaction-source={compaction.source}
              data-compaction-owner={compaction.owner}
              className="text-3xs text-muted-foreground/90 tabular-nums"
            >
              {isKo ? "자동 압축 기준" : "Auto-compact at"} {thresholdPercent}%
              {thresholdTokens !== null ? ` (${compact(thresholdTokens)} tokens)` : ""}
              {compaction.wouldTrigger ? (isKo ? " · 기준 도달" : " · threshold reached") : ""}
            </div>
          ) : compaction.source === "desk_bot_window" ? (
            <div
              data-testid="context-compaction-policy"
              data-compaction-source={compaction.source}
              data-compaction-owner={compaction.owner}
              className="text-3xs text-muted-foreground/90 tabular-nums"
            >
              {isKo
                ? `최근 ${compaction.recentMessagesWindow ?? 20}개 메시지 유지 · 전역 사용자 임계값 미적용`
                : `Last ${compaction.recentMessagesWindow ?? 20} messages · Global user threshold not applied`}
            </div>
          ) : null}
          <div
            data-testid="context-compaction-source"
            data-compaction-source={compaction.source}
            data-compaction-owner={compaction.owner}
            className="text-3xs text-muted-foreground/80 tabular-nums"
          >
            {compactionSourceLabel(compaction, isKo)}
          </div>
          <div
            data-testid="context-compaction-counts"
            data-compaction-count-status={compaction.countStatus ?? "exact"}
            className="text-3xs text-muted-foreground/75 tabular-nums"
          >
            {compactionCountsText(compaction, isKo)}
          </div>
          {compaction.idle && (
            <div
              data-testid="context-compaction-idle"
              className="text-3xs text-muted-foreground/80 tabular-nums"
            >
              {idleCompactionText(compaction.idle, isKo)}
            </div>
          )}
          {session && !session.archivedAt && (
            <details key={session.id} className="group pt-(--s0_5u)">
              <summary
                data-testid="session-compaction-toggle"
                className="inline-flex cursor-pointer list-none items-center gap-(--s1u) rounded-[var(--r-sm)] text-2xs font-medium text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/60 pointer-coarse:min-h-[var(--sz-control-lg)] [&::-webkit-details-marker]:hidden"
              >
                <ChevronDown
                  aria-hidden="true"
                  className="size-[var(--sz-icon-sm)] shrink-0 transition-transform group-open:rotate-180"
                />
                {isKo ? "이 대화만 다르게" : "This conversation only"}
              </summary>
              <SessionCompactionControls session={session} compaction={compaction} />
            </details>
          )}
        </div>
      )}
    </section>
  );
}

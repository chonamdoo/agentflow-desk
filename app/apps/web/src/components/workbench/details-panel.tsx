import {
  type ForkOrigin,
  isSideChatSession,
  type Session,
  type SessionChecks,
  type SessionCompactionPolicy,
  type UpdateSessionRequest,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Brain, ChevronDown, FoldVertical, MessageSquareText } from "lucide-react";
import { type ReactNode, useId, useState } from "react";
import { toast } from "sonner";
import { ProviderMark } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { AutonomyBadge } from "@/components/thread/autonomy";
import { AuthoritySummary, Button, Input } from "@/components/ui/design-system";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Switch } from "@/components/ui/switch";
import { usageKeys } from "@/components/usage/api";
import {
  SessionCostText,
  SessionTotalTokensText,
  useLiveSessionUsage,
} from "@/components/usage/session-cost";
import { useClient } from "@/lib/api";
import { useCompactSession } from "@/lib/compact-session";
import { forkOriginLabel, forkOriginText } from "@/lib/fork-origin";
import { ago, compact, duration, statusLabel } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSession, useSnapshotData } from "@/lib/queries";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useVoiceStore } from "@/stores/voice";
import { LoadedConfig } from "./loaded-config";

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[110px_1fr] items-baseline gap-3 py-1.5 text-[13px]">
      <span className="text-2xs text-muted-foreground">{label}</span>
      <span className="min-w-0 break-words">{children}</span>
    </div>
  );
}

const startedByLabel = {
  user: "You",
  orchestrator: "Orchestrator",
  pm: "Project manager",
  automation: "Automation",
};

/**
 * The session's project checks, frozen when it was created (§9 Project checks): exactly what
 * CodeDen runs for it, whatever its agent writes in `.codeden/project.json` since.
 */
function ChecksRow({ checks }: { checks: SessionChecks }) {
  const seen = new Map<string, number>();
  return (
    <Row label="Checks">
      <ul className="space-y-0.5" data-testid="session-checks">
        {checks.commands.map((c) => {
          const base = `${c.command}:${c.timeoutSec ?? ""}`;
          const count = (seen.get(base) ?? 0) + 1;
          seen.set(base, count);
          return (
            <li key={`${base}#${count}`} className="flex items-baseline gap-1.5">
              <code className="min-w-0 truncate font-mono text-[12px]" title={c.command}>
                {c.command}
              </code>
              {c.timeoutSec !== undefined && (
                <span className="shrink-0 text-2xs text-muted-foreground">
                  · {duration(c.timeoutSec * 1000)} limit
                </span>
              )}
            </li>
          );
        })}
      </ul>
      <span className="block text-2xs text-muted-foreground">
        {checks.untilPass
          ? `Keeps going until they pass, up to ${checks.maxRounds} ${checks.maxRounds === 1 ? "round" : "rounds"}`
          : "Keep going until checks pass is off"}
        {" · fixed when the session started"}
      </span>
    </Row>
  );
}

/**
 * The session a fork, a handoff or a review came from, the checkpoint its worktree started at
 * and, for a fork from a turn ("Fork from here"), where its conversation ends (§9).
 */
function ForkedFromRow({ origin }: { origin: ForkOrigin }) {
  const source = useSession(origin.sessionId);
  const text = forkOriginText(origin);
  return (
    <Row label={forkOriginLabel(origin).from}>
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: origin.sessionId }}
        className="underline-offset-2 hover:underline"
      >
        {source ? (source.title ?? source.purpose) : origin.sessionId}
      </Link>
      <span className="block text-2xs text-muted-foreground">{text.code}</span>
      {text.conversation && (
        <span className="block text-2xs text-muted-foreground">{text.conversation}</span>
      )}
    </Row>
  );
}

/**
 * "Compact now": the provider summarizes the conversation to free up context, as a turn of its
 * own. Shown only where the provider can (`capabilities.compact`); disabled with the reason while
 * it can't run.
 */
function CompactNow({ session }: { session: Session }) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const [open, setOpen] = useState(false);
  const reasonId = useId();
  const action = useCompactSession(session);
  if (!action.supported) return null;
  const info = isKo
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
        >
          <FoldVertical />{" "}
          {action.pending
            ? isKo
              ? "압축 요청 중…"
              : "Requesting…"
            : isKo
              ? "문맥 압축"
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
            {isKo ? "취소" : "Cancel"}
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
  }
}

function parseCompactionThresholdPercent(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const value = Number(trimmed);
  if (!Number.isSafeInteger(value) || value < 1 || value > 100) return null;
  return value;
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
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const parsedPct = parseCompactionThresholdPercent(draftPct);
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
        min={1}
        max={100}
        step={1}
        aria-label={isKo ? "세션 자동 압축 임계값(%)" : "Session auto-compact threshold (%)"}
        data-testid="compaction-threshold-input"
        value={draftPct}
        onChange={(e) => setDraftState({ base: serverThreshold, value: e.target.value })}
        disabled={updatePolicy.isPending}
        className="h-7 w-16 px-(--s2u) py-0 text-2xs tabular-nums md:text-2xs"
      />
      <Button
        type="button"
        size="xs"
        variant="outline"
        data-testid="compaction-apply-custom"
        disabled={!validPct || updatePolicy.isPending}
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
        onClick={() => updatePolicy.mutate({ autoCompactMode: "inherit" })}
      >
        {isKo ? "해제" : "Release"}
      </Button>
    </div>
  );
}

/**
 * How full the context window is, as the provider last reported it in this view, and the
 * session's cost from the usage ledger. A figure that wasn't reported shows as "—" (§12.6).
 */
function ContextWindow({ session }: { session: Session }) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const liveUsage = useTranscriptsStore((s) => s.byId[session.id]?.usage ?? null);
  const { data: sessionUsage } = useLiveSessionUsage(
    session.id,
    `${session.model}:${session.status}`,
  );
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
  const compaction = restContext?.compaction;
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
        <CompactNow key={session.id} session={session} />
      </div>
      {pct !== null && (
        <div className="h-1.5 overflow-hidden rounded-full bg-[var(--sunk,var(--muted))]">
          <div
            className="h-full rounded-full bg-primary transition-all"
            style={{
              width: `${pct}%`,
              background:
                pct >= 85
                  ? "var(--failed, var(--status-failed))"
                  : pct >= 65
                    ? "var(--needs, var(--status-waiting))"
                    : "var(--done, var(--status-done))",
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
        <SessionCostText sessionId={session.id} />
      </div>
      {hasCumulativeTotals && (
        <div className="flex items-center justify-between gap-(--s3u) text-3xs text-muted-foreground tabular-nums">
          <span>{isKo ? "누적 토큰" : "Cumulative total"}</span>
          <SessionTotalTokensText sessionId={session.id} />
        </div>
      )}
      {compaction && (
        <div className="space-y-(--s1u) pt-(--s0_5u)">
          {thresholdPercent !== null && (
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
          )}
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
            className="text-3xs text-muted-foreground/75 tabular-nums"
          >
            {isKo
              ? `압축 횟수 · 자동 ${compaction.autoCompactCount} · 수동 ${compaction.manualCompactCount} · 합계 ${compaction.totalCompactCount}`
              : `Compactions · Auto ${compaction.autoCompactCount} · Manual ${compaction.manualCompactCount} · Total ${compaction.totalCompactCount}`}
          </div>
          {!session.archivedAt && (
            <SessionCompactionControls key={session.id} session={session} compaction={compaction} />
          )}
        </div>
      )}
    </section>
  );
}

export function DetailsPanel({ session }: { session: Session }) {
  const { t } = useI18n();
  const muted = useVoiceStore((s) => Boolean(s.muted[session.id]));
  const setMuted = useVoiceStore((s) => s.setMuted);
  const openSideChat = useLayoutStore((s) => s.openSideChat);
  const sideChats = useSnapshotData(
    (s) =>
      s.sessions
        .filter(
          (candidate) =>
            isSideChatSession(candidate) &&
            candidate.forkedFrom?.sessionId === session.id &&
            !candidate.archivedAt,
        )
        .sort((a, b) => b.createdAt.localeCompare(a.createdAt)),
    [],
  );

  return (
    <div className="h-full min-h-0 space-y-4 overflow-y-auto p-4 pb-12 scroll-pb-12 scroll-thin">
      <AuthoritySummary
        heading="Verified session summary"
        items={[
          {
            key: "status",
            label: "Status",
            value: statusLabel[session.status],
          },
          {
            key: "work-key",
            label: "Work key",
            value: <code className="font-mono text-[12px]">{session.workKey}</code>,
          },
          {
            key: "autonomy",
            label: "Autonomy",
            value: <AutonomyBadge level={session.autonomy} />,
          },
          ...(session.checks && session.checks.commands.length > 0
            ? [
                {
                  key: "checks",
                  label: "Check gate",
                  value: `${session.checks.commands.length} configured${session.checks.untilPass ? ` · up to ${session.checks.maxRounds} rounds` : ""}`,
                },
              ]
            : []),
        ]}
      />

      <section
        aria-label="Stable session fields"
        className="divide-y divide-[var(--line,var(--border))] rounded-[var(--r-xl,14px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-1 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]"
      >
        <div className="flex items-center justify-between py-2">
          <span className="text-3xs font-semibold tracking-wider text-[var(--fg3,var(--muted-foreground))] uppercase">
            Stable fields
          </span>
          <span className="rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 text-3xs text-[var(--fg3,var(--muted-foreground))]">
            Contract
          </span>
        </div>
        <Row label="Status">
          {statusLabel[session.status]}
          {session.progress && (
            <span className="block text-2xs text-muted-foreground">{session.progress.text}</span>
          )}
        </Row>
        <Row label="Purpose">{session.purpose}</Row>
        <Row label="Work key">
          <code className="font-mono text-[12px]">{session.workKey}</code>
        </Row>
        {session.forkedFrom && <ForkedFromRow origin={session.forkedFrom} />}
        <Row label="Provider">
          <span className="inline-flex items-center gap-1.5">
            <ProviderMark provider={session.provider} /> {session.provider} ·{" "}
            {session.model ?? "default"}
            {session.effort ? ` · ${session.effort}` : ""}
          </span>
        </Row>
        <Row label="Autonomy">
          <AutonomyBadge level={session.autonomy} />
        </Row>
        {session.checks && session.checks.commands.length > 0 && (
          <ChecksRow checks={session.checks} />
        )}
        {session.branch && (
          <Row label="Branch">
            <code className="font-mono text-[12px]">{session.branch}</code>{" "}
            <span className="text-2xs text-muted-foreground">from {session.baseBranch}</span>
          </Row>
        )}
        {session.worktreePath ? (
          <Row label="Worktree">
            <code className="font-mono text-[11.5px] text-muted-foreground">
              {session.worktreePath}
            </code>
          </Row>
        ) : (
          <Row label="Folder">
            <code className="font-mono text-[11.5px] text-muted-foreground">{session.cwd}</code>
          </Row>
        )}
        {session.scope.paths && (
          <Row label="Scope">
            <code className="font-mono text-[12px]">{session.scope.paths.join(", ")}</code>
          </Row>
        )}
      </section>

      <div className="rounded-[var(--r-xl,14px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3.5 shadow-[var(--lift-1)]">
        <ContextWindow session={session} />
      </div>

      {sideChats.length > 0 && (
        <section
          aria-label={t("sideChat.plural")}
          data-testid="details-side-chats"
          className="space-y-2 rounded-[var(--r-xl,14px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3.5 shadow-[var(--lift-1)]"
        >
          <div className="flex items-center justify-between gap-2">
            <h3 className="flex items-center gap-1.5 text-2xs font-medium tracking-wider text-muted-foreground uppercase">
              <MessageSquareText className="size-3.5" />
              {t("sideChat.plural")}
            </h3>
            <span className="font-mono text-3xs text-muted-foreground tabular-nums">
              {sideChats.length}
            </span>
          </div>
          <ul className="space-y-1">
            {sideChats.map((sc) => (
              <li key={sc.id}>
                <button
                  type="button"
                  onClick={() => openSideChat(session.id, sc.id)}
                  className="flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-[13px] transition-colors hover:bg-[var(--s2,var(--accent))]"
                >
                  <StatusDot status={sc.status} />
                  <span className="min-w-0 flex-1 truncate">{sc.title ?? sc.purpose}</span>
                  <span className="shrink-0 text-3xs text-muted-foreground">
                    {ago(sc.updatedAt)}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}

      <details
        className="group rounded-[var(--r-xl,14px)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] shadow-[var(--lift-1)]"
        data-testid="details-diagnostics"
      >
        <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-3.5 py-2.5 text-2xs font-medium text-[var(--fg2,var(--foreground))] [&::-webkit-details-marker]:hidden">
          <span className="inline-flex items-center gap-1.5">
            <ChevronDown className="size-3.5 text-[var(--fg3,var(--muted-foreground))] transition-transform group-open:rotate-180" />
            Diagnostics
          </span>
          <span className="text-3xs text-[var(--fg4,var(--muted-foreground))]">
            May change without notice
          </span>
        </summary>
        <div className="space-y-4 border-t border-[var(--line,var(--border))] px-3.5 py-3">
          <Row label="Started by">
            {startedByLabel[session.startedBy.kind]} · {ago(session.createdAt)}
          </Row>
          <LoadedConfig session={session} />
          <div className="flex items-center justify-between gap-3 text-[13px]">
            <span>
              Read this session aloud
              <span className="block text-2xs text-muted-foreground">
                When read-aloud is on in Settings › Voice
              </span>
            </span>
            <Switch
              checked={!muted}
              onCheckedChange={(on) => setMuted(session.id, !on)}
              aria-label="Read this session aloud"
            />
          </div>
          <p className="flex items-center gap-1.5 text-3xs text-muted-foreground/70">
            <Brain className="size-3" /> Session {session.id} · resumable
            {session.resumeToken ? "" : " after first turn"}
          </p>
        </div>
      </details>
    </div>
  );
}

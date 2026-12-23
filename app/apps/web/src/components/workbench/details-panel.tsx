import {
  type ForkOrigin,
  isSideChatSession,
  type Session,
  type SessionChecks,
  type SessionStatus,
  type StartedBy,
} from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Brain, ChevronDown, MessageSquareText } from "lucide-react";
import type { ReactNode } from "react";
import { ProviderMark } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { ContextWindow } from "@/components/composer/context-window";
import { AutonomyBadge } from "@/components/thread/autonomy";
import { AuthoritySummary } from "@/components/ui/design-system";
import { Switch } from "@/components/ui/switch";
import { useCapNote, useOwnerCap } from "@/lib/autonomy-cap";
import { agoLocalized, duration } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useSession, useSnapshotData } from "@/lib/queries";
import { useLayoutStore } from "@/stores/layout";
import { useVoiceStore } from "@/stores/voice";
import { LoadedConfig } from "./loaded-config";
import type { TranslateFn } from "./loaded-hooks";

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[110px_1fr] items-baseline gap-3 py-1.5 text-[13px]">
      <span className="text-2xs text-muted-foreground">{label}</span>
      <span className="min-w-0 break-words">{children}</span>
    </div>
  );
}

const STATUS_KEYS: Record<SessionStatus, MessageKey> = {
  created: "details.status.created",
  queued: "details.status.queued",
  starting: "details.status.starting",
  running: "details.status.running",
  waiting: "details.status.waiting",
  idle: "details.status.idle",
  interrupted: "details.status.interrupted",
  completed: "details.status.completed",
  failed: "details.status.failed",
  stopped: "details.status.stopped",
};

const STARTED_BY_KEYS: Record<StartedBy["kind"], MessageKey> = {
  user: "details.startedBy.user",
  orchestrator: "details.startedBy.orchestrator",
  pm: "details.startedBy.pm",
  automation: "details.startedBy.automation",
};

function forkOriginFromKey(origin: ForkOrigin): MessageKey {
  if (origin.kind === "handoff") return "details.fork.from.handoff";
  if (origin.kind === "review") return "details.fork.from.review";
  if (origin.kind === "side_chat") return "details.fork.from.side_chat";
  return "details.fork.from.fork";
}

function localizedForkOriginText(
  origin: ForkOrigin,
  t: TranslateFn,
): { code: string; conversation: string | null } {
  const n = origin.turnNumber ?? null;
  if (origin.kind === "side_chat") {
    return {
      code: t("details.fork.code.sideChat"),
      conversation: origin.turnId
        ? n
          ? t("details.fork.conv.sideChatTurn", { turn: n })
          : t("details.fork.conv.sideChatEarlier")
        : t("details.fork.conv.sideChat"),
    };
  }
  if (origin.turnId) {
    return {
      code:
        origin.checkpoint === null
          ? t("details.fork.code.branch")
          : n
            ? t("details.fork.code.afterTurn", { turn: n })
            : t("details.fork.code.endOfTurn"),
      conversation: n
        ? t("details.fork.conv.upToTurn", { turn: n })
        : t("details.fork.conv.upToForkTurn"),
    };
  }
  return {
    code:
      origin.checkpoint === null
        ? t("details.fork.code.branch")
        : origin.checkpoint === 0
          ? t("details.fork.code.atStart")
          : t("details.fork.code.afterTurn", { turn: origin.checkpoint }),
    conversation:
      origin.kind === "handoff"
        ? t("details.fork.conv.handoff")
        : origin.kind === "review"
          ? t("details.fork.conv.review")
          : null,
  };
}

function ChecksRow({ checks }: { checks: SessionChecks }) {
  const { t } = useI18n();
  const seen = new Map<string, number>();
  const untilPassText = checks.untilPass
    ? checks.maxRounds === 1
      ? t("details.checks.untilPassOne")
      : t("details.checks.untilPassMany", { count: checks.maxRounds })
    : t("details.checks.untilPassOff");
  return (
    <Row label={t("details.field.checks")}>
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
                  {t("details.checks.limit", { duration: duration(c.timeoutSec * 1000) })}
                </span>
              )}
            </li>
          );
        })}
      </ul>
      <span className="block text-2xs text-muted-foreground">
        {untilPassText}
        {t("details.checks.fixed")}
      </span>
    </Row>
  );
}

function ForkedFromRow({ origin }: { origin: ForkOrigin }) {
  const { t } = useI18n();
  const source = useSession(origin.sessionId);
  const text = localizedForkOriginText(origin, t);
  return (
    <Row label={t(forkOriginFromKey(origin))}>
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

export function DetailsPanel({ session }: { session: Session }) {
  const { t, lang } = useI18n();
  const muted = useVoiceStore((s) => Boolean(s.muted[session.id]));
  const lowered = useCapNote(useOwnerCap())(session.autonomy);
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
  const statusText = t(STATUS_KEYS[session.status]);

  return (
    <div
      data-testid="details-panel"
      className="h-full min-h-0 space-y-4 overflow-y-auto p-4 pb-12 scroll-pb-12 scroll-thin"
    >
      <AuthoritySummary
        heading={t("details.summary.heading")}
        items={[
          {
            key: "status",
            label: t("details.field.status"),
            value: statusText,
          },
          {
            key: "work-key",
            label: t("details.field.workKey"),
            value: <code className="font-mono text-[12px]">{session.workKey}</code>,
          },
          {
            key: "autonomy",
            label: t("details.field.autonomy"),
            value: <AutonomyBadge level={session.autonomy} />,
          },
          ...(session.checks && session.checks.commands.length > 0
            ? [
                {
                  key: "checks",
                  label: t("details.field.checkGate"),
                  value: session.checks.untilPass
                    ? t("details.checks.gateUntilPass", {
                        count: session.checks.commands.length,
                        maxRounds: session.checks.maxRounds,
                      })
                    : t("details.checks.gateConfigured", {
                        count: session.checks.commands.length,
                      }),
                },
              ]
            : []),
        ]}
      />

      <section
        aria-label={t("details.stable.aria")}
        className="divide-y divide-[var(--line,var(--border))] rounded-[var(--r-xl,14px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-1 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]"
      >
        <div className="flex items-center justify-between py-2">
          <span className="text-3xs font-semibold tracking-wider text-[var(--fg3,var(--muted-foreground))] uppercase">
            {t("details.stable.heading")}
          </span>
          <span className="rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 text-3xs text-[var(--fg3,var(--muted-foreground))]">
            {t("details.stable.badge")}
          </span>
        </div>
        <Row label={t("details.field.status")}>
          {statusText}
          {session.progress && (
            <span className="block text-2xs text-muted-foreground">{session.progress.text}</span>
          )}
        </Row>
        <Row label={t("details.field.purpose")}>{session.purpose}</Row>
        <Row label={t("details.field.workKey")}>
          <code className="font-mono text-[12px]">{session.workKey}</code>
        </Row>
        {session.forkedFrom && <ForkedFromRow origin={session.forkedFrom} />}
        <Row label={t("details.field.provider")}>
          <span className="inline-flex items-center gap-1.5">
            <ProviderMark provider={session.provider} /> {session.provider} ·{" "}
            {session.model ?? t("details.defaultModel")}
            {session.effort ? ` · ${session.effort}` : ""}
          </span>
        </Row>
        <Row label={t("details.field.autonomy")}>
          <AutonomyBadge level={session.autonomy} />
          {lowered && <span className="block text-2xs text-muted-foreground">{lowered}</span>}
        </Row>
        {session.checks && session.checks.commands.length > 0 && (
          <ChecksRow checks={session.checks} />
        )}
        {session.branch && (
          <Row label={t("details.field.branch")}>
            <code className="font-mono text-[12px]">{session.branch}</code>{" "}
            {session.baseBranch && (
              <span className="text-2xs text-muted-foreground">
                {t("details.branchFrom", { branch: session.baseBranch })}
              </span>
            )}
          </Row>
        )}
        {session.worktreePath ? (
          <Row label={t("details.field.worktree")}>
            <code className="font-mono text-[11.5px] text-muted-foreground">
              {session.worktreePath}
            </code>
          </Row>
        ) : (
          <Row label={t("details.field.folder")}>
            <code className="font-mono text-[11.5px] text-muted-foreground">{session.cwd}</code>
          </Row>
        )}
        {session.scope.paths && (
          <Row label={t("details.field.scope")}>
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
                    {agoLocalized(sc.updatedAt, lang)}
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
            {t("details.diagnostics.title")}
          </span>
          <span className="text-3xs text-[var(--fg4,var(--muted-foreground))]">
            {t("details.diagnostics.notice")}
          </span>
        </summary>
        <div className="space-y-4 border-t border-[var(--line,var(--border))] px-3.5 py-3">
          <Row label={t("details.field.startedBy")}>
            {t(STARTED_BY_KEYS[session.startedBy.kind])} · {agoLocalized(session.createdAt, lang)}
          </Row>
          <LoadedConfig session={session} />
          <div className="flex items-center justify-between gap-3 text-[13px]">
            <span>
              {t("details.readAloud.title")}
              <span className="block text-2xs text-muted-foreground">
                {t("details.readAloud.hint")}
              </span>
            </span>
            <Switch
              checked={!muted}
              onCheckedChange={(on) => setMuted(session.id, !on)}
              aria-label={t("details.readAloud.title")}
            />
          </div>
          <p className="flex items-center gap-1.5 text-3xs text-muted-foreground/70">
            <Brain className="size-3" />{" "}
            {session.resumeToken
              ? t("details.sessionResumable", { id: session.id })
              : t("details.sessionResumableAfterFirstTurn", { id: session.id })}
          </p>
        </div>
      </details>
    </div>
  );
}

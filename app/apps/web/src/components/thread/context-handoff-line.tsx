import {
  CONTEXT_HANDOFF_NOTICE_CODE,
  ContextHandoffHop,
  type ItemOf,
  type ProviderFailoverEndpoint,
  type Session,
} from "@codeden/contracts";
import { AlertCircle, ArrowRightLeft } from "lucide-react";
import { z } from "zod";
import { ProviderMark } from "@/components/common/bits";
import { resolveProviderDisplayName } from "@/components/usage/format";
import { useI18n } from "@/lib/i18n";
import type { useCachedProviders } from "@/lib/queries";
import { cn } from "@/lib/utils";

const ContextHandoffNoticeDataSchema = z.object({
  seqIndex: z.number().int().positive(),
  sources: z.array(ContextHandoffHop),
  target: ContextHandoffHop,
  note: z.string().nullable().optional(),
});

export interface ContextHandoffStep {
  readonly provider: string;
  readonly label: string;
  readonly accountBadge?: string | null;
}

function accountBadgeOf(endpoint: ProviderFailoverEndpoint): string | null {
  const raw = endpoint.accountLabel?.trim() || endpoint.accountId?.trim() || "";
  if (!raw || raw === "default") return null;
  return raw;
}

export function endpointToHandoffStep(
  endpoint: ProviderFailoverEndpoint,
  providers: ReturnType<typeof useCachedProviders>,
): ContextHandoffStep {
  const model = endpoint.model?.trim();
  const providerName = resolveProviderDisplayName(endpoint.provider, providers);
  const label = model || endpoint.accountLabel?.trim() || providerName;
  const badge = accountBadgeOf(endpoint);
  return {
    provider: endpoint.provider,
    label,
    accountBadge: badge && badge !== label ? badge : null,
  };
}

export function hopToHandoffStep(
  hop: ContextHandoffHop,
  providers: ReturnType<typeof useCachedProviders>,
): ContextHandoffStep {
  const providerName = resolveProviderDisplayName(hop.provider, providers);
  const label = hop.model?.trim() || providerName;
  const displayAccount = hop.accountDisplayName?.trim() || null;
  return {
    provider: hop.provider,
    label,
    accountBadge: displayAccount && displayAccount !== label ? displayAccount : null,
  };
}

export function parseContextHandoffNoticeData(item: ItemOf<"notice">) {
  if (item.code !== CONTEXT_HANDOFF_NOTICE_CODE || !item.data) return null;
  const parsed = ContextHandoffNoticeDataSchema.safeParse(item.data);
  if (!parsed.success || parsed.data.sources.length === 0) return null;
  return parsed.data;
}

export function deriveSessionHandoffSteps(
  session: Session,
  allSessions: readonly Session[],
  providers: ReturnType<typeof useCachedProviders>,
): ContextHandoffStep[] {
  if (session.contextHandoff && session.contextHandoff.sources.length > 0) {
    return [...session.contextHandoff.sources, session.contextHandoff.target].map((hop) =>
      hopToHandoffStep(hop, providers),
    );
  }
  if (session.forkedFrom?.kind !== "handoff") return [];
  const byId = new Map(allSessions.map((entry) => [entry.id, entry]));
  const chain: Session[] = [session];
  const visited = new Set<string>([session.id]);
  let cursor: Session | undefined = session;
  while (cursor?.forkedFrom?.kind === "handoff") {
    const parentId = cursor.forkedFrom.sessionId;
    if (!parentId || visited.has(parentId)) break;
    const parent = byId.get(parentId);
    if (!parent) break;
    visited.add(parentId);
    chain.push(parent);
    cursor = parent;
  }
  if (chain.length < 2) return [];
  return chain.reverse().map((entry) => {
    const providerName = resolveProviderDisplayName(entry.provider, providers);
    const label = entry.model?.trim() || providerName;
    const account = entry.accountId?.trim();
    return {
      provider: entry.provider,
      label,
      accountBadge: account && account !== "default" ? account : null,
    };
  });
}

function StepPill({ step, suffix }: { step: ContextHandoffStep; suffix?: string }) {
  return (
    <span
      data-testid="context-handoff-step"
      className="inline-flex max-w-full min-w-0 items-center gap-1 text-[var(--fg2)]"
    >
      <ProviderMark provider={step.provider} className="size-3.5 shrink-0" />
      {step.accountBadge && (
        <span
          data-testid="context-handoff-account-badge"
          className="inline-flex max-w-24 shrink-0 items-center truncate rounded-[var(--r-sm)] bg-[var(--s2)] px-1 py-0 text-[length:var(--t-3xs)] font-medium text-[var(--fg2)]"
          title={step.accountBadge}
        >
          {step.accountBadge}
        </span>
      )}
      <span className="min-w-0 truncate font-medium text-[var(--fg)]" title={step.label}>
        {step.label}
        {suffix ?? ""}
      </span>
    </span>
  );
}

export function ContextHandoffLine({
  sources,
  target,
  failed = false,
  failureTitle,
  failureDetail,
  onCancel,
  onRetry,
  className,
}: {
  sources: readonly ContextHandoffStep[];
  target?: ContextHandoffStep | null;
  failed?: boolean;
  failureTitle?: string;
  failureDetail?: string;
  onCancel?: () => void;
  onRetry?: () => void;
  className?: string;
}) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  if (failed) {
    const targetName = target?.label ?? sources.at(-1)?.label ?? "";
    const heading =
      failureTitle ??
      (isKo
        ? `${targetName || "다른 모델"}에 대화를 전달하지 못했어요.`
        : `Couldn't hand off the conversation to ${targetName || "the next model"}.`);
    const subcopy =
      failureDetail ??
      (isKo
        ? "이전 대화와 작성 중인 글은 그대로 남아 있어요."
        : "Your previous conversation and draft are preserved.");
    return (
      <div
        role="alert"
        data-testid="context-handoff-line"
        data-state="failed"
        className={cn(
          "flex min-w-0 flex-col gap-1.5 rounded-[var(--r-md)] bg-[color-mix(in_srgb,var(--failed)_10%,transparent)] px-3 py-2 text-[length:var(--t-2xs)]",
          className,
        )}
      >
        <div className="flex min-w-0 items-center gap-1.5 text-[var(--failed)]">
          <AlertCircle className="size-3.5 shrink-0" aria-hidden="true" />
          <strong className="min-w-0 font-medium [overflow-wrap:anywhere]">{heading}</strong>
        </div>
        <span className="text-[var(--fg3)]">{subcopy}</span>
        {(onCancel || onRetry) && (
          <div className="flex flex-wrap items-center gap-3 pt-0.5">
            {onCancel && (
              <button
                type="button"
                data-testid="context-handoff-cancel"
                onClick={onCancel}
                className="nara-focus-inset cursor-pointer border-0 bg-transparent p-0 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] shadow-none hover:text-[var(--fg)]"
              >
                {isKo ? "변경 취소" : "Cancel change"}
              </button>
            )}
            {onRetry && (
              <button
                type="button"
                data-testid="context-handoff-retry"
                onClick={onRetry}
                className="nara-focus-inset cursor-pointer border-0 bg-transparent p-0 text-[length:var(--t-2xs)] font-medium text-[var(--action)] shadow-none hover:underline"
              >
                {isKo ? "다시 시도" : "Retry"}
              </button>
            )}
          </div>
        )}
      </div>
    );
  }

  if (sources.length === 0) return null;
  const visibleSources = target ? sources : sources.slice(0, -1);
  const resolvedTarget = target ?? sources.at(-1) ?? null;
  const counts = new Map<string, number>();
  const keyedSources = visibleSources.map((step) => {
    const base = `${step.provider}:${step.accountBadge ?? ""}:${step.label}`;
    const seen = (counts.get(base) ?? 0) + 1;
    counts.set(base, seen);
    return { key: `${base}#${seen}`, step };
  });

  return (
    <div
      role="status"
      data-testid="context-handoff-line"
      data-state="ok"
      className={cn(
        "flex min-h-7 min-w-0 flex-wrap items-center gap-x-2 gap-y-1 py-1 text-[length:var(--t-2xs)] text-[var(--fg3)]",
        className,
      )}
    >
      <span className="inline-flex shrink-0 items-center gap-1.5 font-medium text-[var(--fg3)]">
        <ArrowRightLeft className="size-3.5 shrink-0" aria-hidden="true" />
        <span>{isKo ? "컨텍스트 인계" : "Context handoff"}</span>
      </span>
      <span className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-1">
        {keyedSources.map((entry, idx) => (
          <StepPill
            key={entry.key}
            step={entry.step}
            suffix={idx < keyedSources.length - 1 ? "," : undefined}
          />
        ))}
        {resolvedTarget && (
          <>
            <span aria-hidden="true" className="shrink-0 text-[var(--fg4)]">
              →
            </span>
            <StepPill step={resolvedTarget} />
          </>
        )}
      </span>
    </div>
  );
}

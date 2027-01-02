import {
  type ProviderFailoverEndpoint,
  type ProviderFailoverPayload,
  Timestamp,
} from "@codeden/contracts";
import { RefreshCw } from "lucide-react";
import { resolveProviderDisplayName } from "@/components/usage/format";
import { directionParticle } from "@/lib/account-rotation";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useCachedProviders } from "@/lib/queries";
import { limitResetLabel } from "@/lib/usage-limit";
import { cn } from "@/lib/utils";
import {
  ContextHandoffLine,
  type ContextHandoffStep,
  endpointToHandoffStep,
} from "./context-handoff-line";

const CAUSES: Record<string, MessageKey> = {
  usage_limit: "thread.failover.limit",
  usage_limit_reached: "thread.failover.limit",
  usage_limit_reached_next_turn_reseed: "thread.failover.limit",
  model_usage_limit_reached: "thread.failover.limit",
  all_exhausted: "thread.failover.limit",
  proactive_quota: "thread.failover.soon",
  proactive_threshold: "thread.failover.soon",
  account_unavailable_fallback: "thread.failover.unavailable",
  reseed_target_revalidated: "thread.failover.rechecked",
};

function AccountName({ name }: { name: string }) {
  return (
    <b className="min-w-0 truncate font-medium" title={name}>
      {name}
    </b>
  );
}

function isSameAccount(from: ProviderFailoverEndpoint, to: ProviderFailoverEndpoint): boolean {
  if (from.provider !== to.provider) return false;
  return from.accountId && to.accountId
    ? from.accountId === to.accountId
    : (from.accountId ?? null) === (to.accountId ?? null) &&
        (from.accountLabel ?? null) === (to.accountLabel ?? null);
}

export function FailoverTimelineLine({
  payload,
  history,
  onCancel,
  onRetry,
}: {
  payload: ProviderFailoverPayload;
  history?: readonly ProviderFailoverPayload[];
  onCancel?: () => void;
  onRetry?: () => void;
}) {
  const { lang, t } = useI18n();
  const providers = useCachedProviders();
  const nameOf = (endpoint: ProviderFailoverEndpoint) =>
    endpoint.accountLabel?.trim() || resolveProviderDisplayName(endpoint.provider, providers);
  const causeKey = CAUSES[payload.reason];
  const cause = causeKey ? ` ${t(causeKey)}` : "";
  const sameAccount = payload.to !== null && isSameAccount(payload.from, payload.to);
  const fromModel = payload.from.model?.trim();
  const toModel = payload.to?.model?.trim();
  const nextModel = sameAccount && toModel && toModel !== fromModel ? toModel : null;
  const from = (nextModel && fromModel) || nameOf(payload.from);
  const to = payload.to && !sameAccount ? nameOf(payload.to) : nextModel;
  const resetsAt = payload.resetsAt?.trim();
  const outcome =
    to !== null
      ? t(causeKey ? "thread.failover.continues" : "thread.failover.switched", {
          particle: directionParticle(to),
        })
      : sameAccount
        ? t("thread.failover.sameAccount")
        : [
            t("thread.failover.noTarget"),
            resetsAt
              ? t("thread.failover.resets", {
                  when: Timestamp.safeParse(resetsAt).success
                    ? limitResetLabel(resetsAt, lang)
                    : resetsAt,
                })
              : null,
          ]
            .filter(Boolean)
            .join(" · ");

  const chain = history && history.length > 0 ? history : [payload];
  if (payload.to === null && (onCancel || onRetry)) {
    const failedTarget = endpointToHandoffStep(payload.from, providers);
    return (
      <div data-testid="failover-timeline-line" data-reason={payload.reason}>
        <ContextHandoffLine
          sources={[failedTarget]}
          target={failedTarget}
          failed
          failureTitle={`${from}${cause} · ${outcome}`}
          onCancel={onCancel}
          onRetry={onRetry}
        />
      </div>
    );
  }

  if (chain.length >= 2) {
    const sources: ContextHandoffStep[] = [];
    for (const item of chain) {
      sources.push(endpointToHandoffStep(item.from, providers));
    }
    const targetStep = payload.to ? endpointToHandoffStep(payload.to, providers) : null;
    return (
      <div data-testid="failover-timeline-line" data-reason={payload.reason}>
        <ContextHandoffLine sources={sources} target={targetStep} />
      </div>
    );
  }

  return (
    <div
      role="status"
      data-testid="failover-timeline-line"
      data-reason={payload.reason}
      className={cn(
        "flex min-h-7 min-w-0 items-center gap-[var(--s3u)] pl-0.5 text-[length:var(--t-2xs)]",
        payload.to === null ? "text-[var(--failed)]" : "text-[var(--fg3)]",
      )}
    >
      <RefreshCw className="size-[var(--sz-icon-md)] shrink-0" aria-hidden="true" />
      <span className="flex min-w-0 whitespace-pre">
        <AccountName name={from} />
        <span className={cn(to === null ? "min-w-0 truncate" : "shrink-0")}>
          {to === null ? `${cause} · ${outcome}` : `${cause} → `}
        </span>
        {to !== null && (
          <>
            <AccountName name={to} />
            <span className="shrink-0">{outcome}</span>
          </>
        )}
      </span>
    </div>
  );
}

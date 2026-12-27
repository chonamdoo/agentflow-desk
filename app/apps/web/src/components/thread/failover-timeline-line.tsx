import type { ProviderFailoverEndpoint, ProviderFailoverPayload } from "@codeden/contracts";
import { RefreshCw } from "lucide-react";
import { resolveProviderDisplayName } from "@/components/usage/format";
import { directionParticle } from "@/lib/account-rotation";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useCachedProviders } from "@/lib/queries";
import { limitResetLabel } from "@/lib/usage-limit";
import { cn } from "@/lib/utils";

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

export function FailoverTimelineLine({ payload }: { payload: ProviderFailoverPayload }) {
  const { lang, t } = useI18n();
  const providers = useCachedProviders();
  const nameOf = (endpoint: ProviderFailoverEndpoint) =>
    endpoint.accountLabel?.trim() || resolveProviderDisplayName(endpoint.provider, providers);
  const causeKey = CAUSES[payload.reason];
  const cause = causeKey ? ` ${t(causeKey)}` : "";
  const from = nameOf(payload.from);
  const to = payload.to ? nameOf(payload.to) : null;
  const outcome =
    to === null
      ? [
          t("thread.failover.noTarget"),
          payload.resetsAt
            ? t("thread.failover.resets", { when: limitResetLabel(payload.resetsAt, lang) })
            : null,
        ]
          .filter(Boolean)
          .join(" · ")
      : t(causeKey ? "thread.failover.continues" : "thread.failover.switched", {
          particle: directionParticle(to),
        });
  return (
    <div
      role="status"
      data-testid="failover-timeline-line"
      data-reason={payload.reason}
      className={cn(
        "flex min-h-7 min-w-0 items-center gap-[var(--s3u)] pl-0.5 text-[length:var(--t-2xs)]",
        to === null ? "text-[var(--failed)]" : "text-[var(--fg3)]",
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

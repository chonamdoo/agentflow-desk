import type { RiskBriefing } from "@/lib/api/risk-briefing-api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const SHOWN = 5;

const TIER_LABEL: Record<RiskBriefing["riskTier"], MessageKey> = {
  low: "workAssist.risk.tier.low",
  standard: "workAssist.risk.tier.standard",
  human_required: "workAssist.risk.tier.human_required",
};

const PATH_REASON: Record<string, MessageKey> = {
  deleted_path: "workAssist.risk.path.deleted_path",
  secret_path: "workAssist.risk.path.secret_path",
  migration_path: "workAssist.risk.path.migration_path",
  auth_security_path: "workAssist.risk.path.auth_security_path",
  ci_or_config_path: "workAssist.risk.path.ci_or_config_path",
  policy_path: "workAssist.risk.path.policy_path",
  legal_notice_path: "workAssist.risk.path.legal_notice_path",
  human_required_path: "workAssist.risk.path.human_required_path",
};

const CHECK_STATUS: Record<string, MessageKey> = {
  failed: "workAssist.risk.status.failed",
  stale: "workAssist.risk.status.stale",
  not_run: "workAssist.risk.status.not_run",
};

const CHECK_REASON: Record<string, MessageKey> = {
  no_completion_checks_run: "workAssist.risk.reason.no_completion_checks_run",
  config_changed: "workAssist.risk.reason.config_changed",
  code_changed: "workAssist.risk.reason.code_changed",
  newer_turn: "workAssist.risk.reason.newer_turn",
  check_in_progress: "workAssist.risk.reason.check_in_progress",
  check_state_unavailable: "workAssist.risk.reason.check_state_unavailable",
  superseded_by_retry: "workAssist.risk.reason.superseded_by_retry",
  limit_reached: "workAssist.risk.reason.limit_reached",
  stopped: "workAssist.risk.reason.stopped",
};

export function hasRiskBriefingContent(briefing: RiskBriefing): boolean {
  return (
    briefing.riskTier === "human_required" ||
    briefing.diffIncomplete ||
    briefing.hardestToUndoPaths.length > 0 ||
    briefing.verifiedScope.length > 0 ||
    briefing.unverifiedScope.length > 0
  );
}

export function RiskBriefingCard({ briefing }: { briefing: RiskBriefing }) {
  const { t } = useI18n();
  const paths = briefing.hardestToUndoPaths.slice(0, SHOWN);
  const morePaths = briefing.hardestToUndoTotalCount - paths.length;
  const unverified = briefing.unverifiedScope.slice(0, SHOWN);
  const moreUnverified = briefing.unverifiedScope.length - unverified.length;
  return (
    <section
      data-testid="diff-risk-briefing"
      data-risk-tier={briefing.riskTier}
      aria-label={t("workAssist.risk.title")}
      className="space-y-1.5 break-words rounded-[var(--r-md)] border border-line bg-s1 p-2.5 t-2xs text-fg2"
    >
      <p className="font-medium text-fg">
        {t("workAssist.risk.title")} · {t(TIER_LABEL[briefing.riskTier])}
      </p>
      {paths.length > 0 && (
        <div>
          <p className="text-fg3">
            {t("workAssist.risk.hardToUndo", { count: briefing.hardestToUndoTotalCount })}
          </p>
          <ul>
            {paths.map((entry) => {
              const reason = PATH_REASON[entry.reason];
              return (
                <li key={entry.path}>
                  <span className="break-all font-mono text-fg">{entry.path}</span>
                  {" · "}
                  {reason ? t(reason) : entry.reason}
                </li>
              );
            })}
          </ul>
          {morePaths > 0 && <p>{t("workAssist.more", { count: morePaths })}</p>}
        </div>
      )}
      {unverified.length > 0 && (
        <div>
          <p className="text-fg3">
            {t("workAssist.risk.unverified", {
              count: `${briefing.unverifiedScope.length}${briefing.unverifiedTruncated ? "+" : ""}`,
            })}
          </p>
          <ul>
            {unverified.map((check) => {
              const status = CHECK_STATUS[check.status];
              const known = check.reason ? CHECK_REASON[check.reason] : undefined;
              const reason = known
                ? t(known)
                : check.reason && check.reason !== check.status
                  ? t("workAssist.risk.reason.other", { code: check.reason })
                  : null;
              return (
                <li key={JSON.stringify(check)}>
                  <span className={cn(check.status === "failed" && "text-[var(--failed)]")}>
                    {status ? t(status) : check.status}
                  </span>
                  {check.command ? (
                    <>
                      {" · "}
                      <span className="break-all font-mono">{check.command}</span>
                    </>
                  ) : null}
                  {reason ? ` · ${reason}` : null}
                </li>
              );
            })}
          </ul>
          {moreUnverified > 0 && <p>{t("workAssist.more", { count: moreUnverified })}</p>}
        </div>
      )}
      {briefing.verifiedScope.length > 0 && (
        <p>
          {t("workAssist.risk.verified", {
            count: `${briefing.verifiedScope.length}${briefing.verifiedTruncated ? "+" : ""}`,
          })}
        </p>
      )}
      {briefing.diffIncomplete && <p>{t("workAssist.risk.incomplete")}</p>}
    </section>
  );
}

import type { CompletionChecksSettings } from "@codeden/contracts";
import { SettingsSection } from "@/components/settings/settings-ui";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ApiRequestError } from "@/lib/api/http";
import { messageTimestamp } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import {
  useCompletionChecksAvailable,
  useCompletionChecksSettings,
  useSaveCompletionChecks,
} from "./api";

const ERROR_KEYS: Record<string, MessageKey> = {
  completion_checks_changed: "completionChecks.error.changed",
  completion_checks_empty: "completionChecks.error.empty",
  project_config_invalid: "completionChecks.error.configInvalid",
  owner_required: "completionChecks.ownerRequired",
  project_not_found: "completionChecks.error.projectNotFound",
};

const codeOf = (error: unknown) => (error instanceof ApiRequestError ? error.code : "");

const UNAVAILABLE: Record<string, { title: MessageKey; note: MessageKey }> = {
  no_checks: { title: "completionChecks.empty.title", note: "completionChecks.empty.note" },
  config_invalid: {
    title: "completionChecks.invalid.title",
    note: "completionChecks.invalid.note",
  },
  remote_host: { title: "completionChecks.remote.title", note: "completionChecks.remote.note" },
};

const UNKNOWN_UNAVAILABLE = {
  title: "completionChecks.unknown.title",
  note: "completionChecks.unknown.note",
} as const;

export function CompletionChecksSection({ projectId }: { projectId: string }) {
  const available = useCompletionChecksAvailable();
  if (!available) return null;
  return <Section projectId={projectId} />;
}

function Section({ projectId }: { projectId: string }) {
  const { t } = useI18n();
  const settings = useCompletionChecksSettings(projectId, true);
  const save = useSaveCompletionChecks(projectId);
  if (codeOf(settings.error) === "capability_unavailable") return null;
  const failure = save.error ?? settings.error;
  const failureKey = failure ? ERROR_KEYS[codeOf(failure)] : undefined;

  return (
    <SettingsSection
      title={t("completionChecks.title")}
      description={t("completionChecks.description", {
        max: settings.data?.maxReturns ?? 3,
      })}
      testId="completion-checks"
    >
      <div className="space-y-[var(--s3u)] px-[var(--s4u)] py-[var(--s3_5u)]">
        {settings.isPending && <p className="t-2xs ink3">{t("completionChecks.loading")}</p>}
        {failure && (
          <p
            role="alert"
            className="t-2xs text-status-failed"
            data-testid="completion-checks-error"
          >
            {failureKey
              ? t(failureKey)
              : t("completionChecks.error.other", {
                  message: failure instanceof Error ? failure.message : String(failure),
                })}
          </p>
        )}
        {settings.error && codeOf(settings.error) !== "owner_required" && (
          <Button size="sm" variant="outline" onClick={() => void settings.refetch()}>
            {t("completionChecks.retry")}
          </Button>
        )}
        {settings.data && (
          <State
            settings={settings.data}
            pending={save.isPending}
            onApprove={(approvedHash) => save.mutate({ enabled: true, approvedHash })}
            onDisable={() => save.mutate({ enabled: false })}
          />
        )}
      </div>
    </SettingsSection>
  );
}

function State({
  settings,
  pending,
  onApprove,
  onDisable,
}: {
  settings: CompletionChecksSettings;
  pending: boolean;
  onApprove: (hash: string) => void;
  onDisable: () => void;
}) {
  const { t, lang } = useI18n();
  const { approval, current, unavailableReason, enabled } = settings;
  const blocked =
    unavailableReason === null ? null : (UNAVAILABLE[unavailableReason] ?? UNKNOWN_UNAVAILABLE);
  const approved = approval.state === "approved";
  const changed = approval.state === "changed";
  const hash =
    !blocked && (approval.state === "not_approved" || changed) ? current?.hash : undefined;
  const canDisable = enabled || approval.state !== "not_approved";

  return (
    <>
      {blocked ? (
        <Status title={t(blocked.title)} note={t(blocked.note)} />
      ) : changed ? (
        <Status
          title={t("completionChecks.changed.title")}
          note={t("completionChecks.changed.note")}
          badge={<Badge tone="needs">{t("completionChecks.badge.confirm")}</Badge>}
        />
      ) : approved && enabled ? (
        <Status
          title={t("completionChecks.on.title")}
          note={
            approval.approvedAt
              ? t("completionChecks.on.note", {
                  time: messageTimestamp(approval.approvedAt, lang),
                })
              : t("completionChecks.on.noteNoTime")
          }
          badge={<Badge tone="done">{t("completionChecks.badge.on")}</Badge>}
        />
      ) : null}
      {current && current.checks.length > 0 && (
        <div className="space-y-[var(--s2u)]">
          <h3 className="t-2xs ink3 font-medium">{t("completionChecks.commands")}</h3>
          <ul
            className="divide-y divide-[var(--line)] border-y border-[var(--line)]"
            data-testid="completion-checks-commands"
          >
            {current.checks.map((check) => (
              <li
                key={check.index}
                className="flex flex-wrap items-baseline gap-x-[var(--s3u)] py-[var(--s2u)]"
              >
                <code className="min-w-0 flex-1 basis-60 font-mono text-2xs break-all whitespace-pre-wrap">
                  {check.command}
                </code>
                <span className="t-2xs ink3 shrink-0">
                  {check.timeoutSec % 60 === 0
                    ? t("completionChecks.timeoutMinutes", { n: check.timeoutSec / 60 })
                    : t("completionChecks.timeoutSeconds", { n: check.timeoutSec })}
                </span>
              </li>
            ))}
          </ul>
          <p className="t-2xs ink3 leading-relaxed">{t("completionChecks.commandsNote")}</p>
        </div>
      )}
      <div className="flex flex-wrap gap-[var(--s2u)]">
        {hash !== undefined && (
          <Button
            size="sm"
            disabled={pending}
            onClick={() => onApprove(hash)}
            data-testid="completion-checks-approve"
          >
            {t(changed ? "completionChecks.approveChanged" : "completionChecks.approve")}
          </Button>
        )}
        {canDisable && (
          <Button
            size="sm"
            variant="outline"
            disabled={pending}
            onClick={onDisable}
            data-testid="completion-checks-disable"
          >
            {t("completionChecks.disable")}
          </Button>
        )}
      </div>
      {settings.duplicateHookNotice && !blocked && !approved && (
        <p className="t-2xs ink3 leading-relaxed">{t("completionChecks.duplicateNotice")}</p>
      )}
    </>
  );
}

function Status({ title, note, badge }: { title: string; note: string; badge?: React.ReactNode }) {
  return (
    <div
      className="flex flex-wrap items-start justify-between gap-[var(--s2u)]"
      data-testid="completion-checks-state"
    >
      <div className="min-w-0 flex-1">
        <p className="t-ui font-medium text-foreground">{title}</p>
        <p className="t-2xs ink3 mt-[var(--s1u)] leading-relaxed">{note}</p>
      </div>
      {badge}
    </div>
  );
}

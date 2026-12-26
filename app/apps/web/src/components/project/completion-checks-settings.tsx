import type { Project } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle } from "lucide-react";
import { useState } from "react";
import { SettingRow, SettingsSection } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import type { ProjectCompletionChecksResponse } from "@/lib/api/completion-checks-api";
import { ApiRequestError } from "@/lib/api/http";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useConnectionStore } from "@/stores/connection";

function completionChecksQueryKey(projectId: string) {
  return ["project-completion-checks", projectId] as const;
}

function isOwnerRequiredError(error: unknown): boolean {
  return (
    error instanceof ApiRequestError && (error.status === 403 || error.code === "owner_required")
  );
}

function isCapabilityUnavailableError(error: unknown): boolean {
  return (
    error instanceof ApiRequestError &&
    (error.status === 503 || error.code === "capability_unavailable")
  );
}

function isHashChangedError(error: unknown): boolean {
  return (
    error instanceof ApiRequestError &&
    error.status === 409 &&
    error.code === "completion_checks_changed"
  );
}

function isChecksEmptyError(error: unknown): boolean {
  return (
    error instanceof ApiRequestError &&
    error.status === 409 &&
    error.code === "completion_checks_empty"
  );
}

function isConfigInvalidError(error: unknown): boolean {
  return (
    error instanceof ApiRequestError &&
    error.status === 409 &&
    error.code === "project_config_invalid"
  );
}

function unavailableReasonText(reason: string, isEn: boolean): string {
  switch (reason) {
    case "no_checks":
      return isEn
        ? "No completion check commands are configured in this project."
        : "이 프로젝트에 설정된 완료 검사 명령이 없어요.";
    case "config_invalid":
      return isEn
        ? "The project completion check configuration is invalid."
        : "프로젝트 완료 검사 설정 파일을 읽을 수 없어요.";
    case "remote_host":
      return isEn
        ? "Completion checks do not run on remote hosts in this version."
        : "원격 호스트 프로젝트에서는 아직 완료 검사를 실행하지 않아요.";
    default:
      return isEn
        ? `Completion checks are unavailable (${reason}).`
        : `완료 검사를 사용할 수 없어요 (${reason}).`;
  }
}

function approvalBadgeText(
  state: ProjectCompletionChecksResponse["approval"]["state"],
  isEn: boolean,
): string {
  switch (state) {
    case "approved":
      return isEn ? "Approved" : "승인됨";
    case "changed":
      return isEn ? "Commands changed · Re-approval required" : "명령 변경 · 재승인 필요";
    case "not_approved":
      return isEn ? "Not approved" : "승인 전";
  }
}

export function CompletionChecksSettings({ project }: { project: Project }) {
  const available = isCapabilityAvailable(useCapabilities(), "sessions.completion_checks");
  if (!available) return null;
  return <CompletionChecksSettingsBody project={project} />;
}

function CompletionChecksSettingsBody({ project }: { project: Project }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang } = useI18n();
  const isEn = lang === "en";
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const [confirmedHash, setConfirmedHash] = useState<string | null>(null);
  const [actionNotice, setActionNotice] = useState<string | null>(null);

  const query = useQuery({
    queryKey: completionChecksQueryKey(project.id),
    queryFn: () => client.completionChecks.get(project.id),
    retry: false,
  });

  const currentHash = query.data?.current?.hash ?? null;

  const enableMutation = useMutation({
    mutationFn: (approvedHash: string) =>
      client.completionChecks.put(project.id, { enabled: true, approvedHash }),
    onSuccess: (next) => {
      setActionNotice(null);
      queryClient.setQueryData(completionChecksQueryKey(project.id), next);
    },
    onError: (error) => {
      if (isHashChangedError(error)) {
        setConfirmedHash(null);
        setActionNotice(
          isEn
            ? "Commands changed. Review the updated commands and approve again."
            : "명령이 바뀌었어요. 새 명령을 확인하고 다시 승인해 주세요.",
        );
        void query.refetch();
        return;
      }
      if (isChecksEmptyError(error)) {
        setConfirmedHash(null);
        setActionNotice(
          isEn
            ? "No completion check commands are configured in this project."
            : "이 프로젝트에 설정된 완료 검사 명령이 없어요. 다시 불러왔어요.",
        );
        void query.refetch();
        return;
      }
      if (isConfigInvalidError(error)) {
        setConfirmedHash(null);
        setActionNotice(
          isEn
            ? "The project completion check configuration is invalid."
            : "프로젝트 완료 검사 설정 파일을 읽을 수 없어요. 다시 불러왔어요.",
        );
        void query.refetch();
        return;
      }
      if (isOwnerRequiredError(error)) {
        setActionNotice(
          isEn
            ? "Only the owner can enable completion checks or approve commands."
            : "소유자만 완료 검사를 켜거나 명령을 승인할 수 있어요.",
        );
        return;
      }
      setActionNotice(
        isEn ? "Could not save completion check approval." : "완료 검사 승인을 저장하지 못했어요.",
      );
    },
  });

  const disableMutation = useMutation({
    mutationFn: async () => {
      try {
        return await client.completionChecks.put(project.id, { enabled: false });
      } catch (error) {
        if (isCapabilityUnavailableError(error)) {
          await client.completionChecks.revoke(project.id);
          return null;
        }
        throw error;
      }
    },
    onSuccess: (next) => {
      setConfirmedHash(null);
      setActionNotice(null);
      if (next) {
        queryClient.setQueryData(completionChecksQueryKey(project.id), next);
      } else {
        void query.refetch();
      }
    },
    onError: (error) => {
      if (isOwnerRequiredError(error)) {
        setActionNotice(
          isEn
            ? "Only the owner can turn off completion checks."
            : "소유자만 완료 검사를 끌 수 있어요.",
        );
        return;
      }
      setActionNotice(
        isEn ? "Could not turn off completion checks." : "완료 검사를 끄지 못했어요.",
      );
    },
  });

  if (query.isError && isCapabilityUnavailableError(query.error)) {
    return null;
  }

  const title = isEn ? "Completion checks" : "완료 검사";
  const description = isEn
    ? "Run approved project commands after a coding turn edits files."
    : "코딩 턴이 파일을 바꾼 뒤 소유자가 승인한 프로젝트 명령을 실행해요.";

  if (query.isPending) {
    return (
      <SettingsSection testId="completion-checks-settings" title={title} description={description}>
        <SettingRow label={isEn ? "Status" : "상태"}>
          <span role="status" className="t-ui text-[var(--fg3)]">
            {isEn ? "Loading…" : "불러오는 중…"}
          </span>
        </SettingRow>
      </SettingsSection>
    );
  }

  if (query.isError) {
    const ownerDenied = isOwnerRequiredError(query.error);
    return (
      <SettingsSection testId="completion-checks-settings" title={title} description={description}>
        <SettingRow label={isEn ? "Status" : "상태"}>
          {ownerDenied ? (
            <div data-testid="completion-checks-owner-notice" className="space-y-1">
              <p className="t-ui text-[var(--fg2)]">
                {isEn
                  ? "Only the owner can enable completion checks or approve commands."
                  : "소유자만 완료 검사를 켜거나 명령을 승인할 수 있어요."}
              </p>
              <Button type="button" size="sm" variant="outline" disabled>
                {isEn ? "Approve & turn on" : "명령 승인하고 켜기"}
              </Button>
            </div>
          ) : (
            <div
              role="alert"
              data-testid="completion-checks-error"
              className="flex flex-wrap items-center gap-2"
            >
              <AlertCircle className="size-4 shrink-0 text-[var(--failed)]" aria-hidden="true" />
              <span className="t-ui text-[var(--fg)]">
                {isEn ? "Failed to load completion checks." : "완료 검사 설정을 불러오지 못했어요."}
              </span>
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={query.isFetching}
                onClick={() => void query.refetch()}
              >
                {isEn ? "Try again" : "다시 시도"}
              </Button>
            </div>
          )}
        </SettingRow>
      </SettingsSection>
    );
  }

  const data = query.data;
  const unavailable = data.unavailableReason !== null || data.current === null;
  const isConfirmed = Boolean(currentHash && confirmedHash === currentHash);
  const busy = enableMutation.isPending || disableMutation.isPending;
  const canEnable =
    !viewOnly &&
    !unavailable &&
    !busy &&
    isConfirmed &&
    data.current !== null &&
    data.current.checks.length > 0 &&
    (!data.enabled || data.approval.state !== "approved");
  const canDisable = !viewOnly && !busy && (data.enabled || data.approval.state !== "not_approved");

  return (
    <SettingsSection testId="completion-checks-settings" title={title} description={description}>
      <SettingRow
        label={isEn ? "Approval state" : "승인 상태"}
        help={
          data.duplicateHookNotice ? (
            <span data-testid="completion-checks-duplicate-notice">
              {isEn
                ? "Checks may run twice when hooks also run them."
                : "다른 훅이 같은 검사를 돌리면 검사가 두 번 돌 수 있어요."}
            </span>
          ) : undefined
        }
        stacked
      >
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-2 text-[length:var(--t-ui)]">
            <span
              data-testid="completion-checks-approval-state"
              data-approval-state={data.approval.state}
              className="rounded-[var(--r-sm)] bg-[var(--s2)] px-2 py-0.5 font-medium text-[var(--fg)]"
            >
              {approvalBadgeText(data.approval.state, isEn)}
            </span>
            <span className="text-[var(--fg3)]">
              {data.enabled
                ? isEn
                  ? `Enabled · Up to ${data.maxReturns} auto-returns`
                  : `켜짐 · 자동 반환 최대 ${data.maxReturns}회`
                : isEn
                  ? "Off"
                  : "꺼짐"}
            </span>
          </div>

          {data.unavailableReason !== null && (
            <p className="text-[length:var(--t-ui)] text-[var(--fg2)]">
              {unavailableReasonText(data.unavailableReason, isEn)}
            </p>
          )}

          {data.current && (
            <div className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] p-3">
              <div className="mb-2 flex flex-wrap items-center justify-between gap-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                <span className="font-mono">{data.current.source}</span>
                <span className="tabular-nums">
                  {isEn
                    ? `${data.current.checks.length} command(s)`
                    : `명령 ${data.current.checks.length}개`}
                </span>
              </div>
              <ul className="space-y-1.5">
                {data.current.checks.map((check) => (
                  <li
                    key={`${check.index}:${check.command}`}
                    className="flex min-w-0 flex-wrap items-baseline justify-between gap-2 rounded-[var(--r-sm)] bg-[var(--card)] px-2.5 py-1.5"
                  >
                    <code className="min-w-0 flex-1 font-mono text-[length:var(--t-2xs)] text-[var(--fg)] [overflow-wrap:anywhere]">
                      {check.command}
                    </code>
                    <span className="shrink-0 text-[length:var(--t-2xs)] tabular-nums text-[var(--fg3)]">
                      {check.timeoutSec}s
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          )}

          {viewOnly && (
            <p data-testid="completion-checks-owner-notice" className="t-ui text-[var(--fg2)]">
              {isEn
                ? "Only the owner can enable completion checks or approve commands."
                : "소유자만 완료 검사를 켜거나 명령을 승인할 수 있어요."}
            </p>
          )}

          {!viewOnly &&
            !unavailable &&
            data.current &&
            (!data.enabled || data.approval.state !== "approved") && (
              <label className="flex items-start gap-2 text-[length:var(--t-ui)] text-[var(--fg2)]">
                <input
                  type="checkbox"
                  data-testid="completion-checks-confirm-checkbox"
                  checked={isConfirmed}
                  onChange={(event) => setConfirmedHash(event.target.checked ? currentHash : null)}
                  className="mt-1"
                />
                <span>
                  {isEn
                    ? "I reviewed these commands and approve running them after coding turns."
                    : "위 명령 내용을 확인했고 코딩 턴 뒤에 실행하는 데 동의합니다."}
                </span>
              </label>
            )}

          <div className="flex flex-wrap items-center gap-2">
            {(!data.enabled || data.approval.state !== "approved") && (
              <Button
                type="button"
                size="sm"
                data-testid="completion-checks-enable-btn"
                disabled={!canEnable}
                onClick={() => {
                  if (currentHash) enableMutation.mutate(currentHash);
                }}
              >
                {isEn ? "Approve & turn on" : "명령 승인하고 켜기"}
              </Button>
            )}
            {(data.enabled || data.approval.state !== "not_approved") && (
              <Button
                type="button"
                size="sm"
                variant="outline"
                data-testid="completion-checks-disable-btn"
                disabled={!canDisable}
                onClick={() => disableMutation.mutate()}
              >
                {isEn ? "Turn off & revoke" : "끄기 및 승인 철회"}
              </Button>
            )}
          </div>

          {actionNotice && (
            <p
              role="alert"
              data-testid="completion-checks-error"
              className="flex items-start gap-2 t-ui text-[var(--fg)]"
            >
              <AlertCircle
                className="mt-0.5 size-4 shrink-0 text-[var(--failed)]"
                aria-hidden="true"
              />
              <span className="min-w-0 break-words">{actionNotice}</span>
            </p>
          )}
        </div>
      </SettingRow>
    </SettingsSection>
  );
}

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { type Ref, useCallback, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { useI18n } from "@/lib/i18n";
import type { useDraftPolicy } from "./use-draft-policy";

type DraftPolicy = ReturnType<typeof useDraftPolicy>;

export interface PolicyDetails {
  message: string;
  label: string;
  originUnknown?: boolean;
}

function formatRecoveryError(
  error: unknown,
  isKo: boolean,
): { forbidden: boolean; message: string } {
  if (error instanceof ApiRequestError) {
    if (error.status === 403 || error.code === "owner_required" || error.code === "forbidden") {
      return {
        forbidden: true,
        message: isKo
          ? "소유자만 설치 출처 복구 상태를 확인하고 실행할 수 있어요."
          : "Only the owner can inspect or confirm installation origin recovery.",
      };
    }
    if (error.status === 409) {
      return {
        forbidden: false,
        message: isKo
          ? "설치 출처 상태가 바뀌어 이전 확인을 적용하지 않았어요. 최신 상태를 다시 확인해 주세요."
          : "Installation origin state changed before confirmation. Review the latest state first.",
      };
    }
    if (error.message.trim().length > 0) {
      return { forbidden: false, message: error.message };
    }
  }
  return {
    forbidden: false,
    message:
      error instanceof Error && error.message.trim().length > 0
        ? error.message
        : isKo
          ? "설치 출처 복구 상태를 확인하지 못했어요."
          : "Couldn't inspect installation origin recovery.",
  };
}

export function DraftPolicyDetails({
  details,
  focusTarget,
  recoveredFocusTarget,
  onClose,
  scopeKey = "",
  onRecovered,
}: {
  details: PolicyDetails;
  focusTarget: () => HTMLElement | null;
  recoveredFocusTarget?: () => HTMLElement | null;
  onClose: () => void;
  scopeKey?: string;
  onRecovered?: () => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const recoveryApi = details.originUnknown
    ? client.sessionPolicy?.installOriginRecovery
    : undefined;
  const queryKey = ["install-origin-recovery", scopeKey] as const;
  const inspectQuery = useQuery({
    queryKey,
    enabled: Boolean(recoveryApi),
    retry: false,
    staleTime: 0,
    gcTime: 0,
    networkMode: "always",
    queryFn: ({ signal }) => {
      if (!recoveryApi) throw new Error("Recovery API unavailable");
      return recoveryApi.inspect({ signal });
    },
  });
  const [approvedKey, setApprovedKey] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [submitFailure, setSubmitFailure] = useState<{
    readonly scope: string;
    readonly forbidden: boolean;
    readonly message: string;
  } | null>(null);
  const submitInFlightRef = useRef(false);
  const mountedRef = useRef(false);
  const recoveredRef = useRef(false);
  const bindContentRef = useCallback((node: HTMLDivElement | null) => {
    mountedRef.current = node !== null;
  }, []);
  const scopeKeyRef = useRef(scopeKey);
  scopeKeyRef.current = scopeKey;

  const activeFailure = submitFailure?.scope === scopeKey ? submitFailure : null;
  const inspectError = inspectQuery.isError ? formatRecoveryError(inspectQuery.error, isKo) : null;
  const isForbidden = Boolean(inspectError?.forbidden || activeFailure?.forbidden);
  const forbiddenMessage =
    (inspectError?.forbidden ? inspectError.message : null) ??
    (activeFailure?.forbidden ? activeFailure.message : null);
  const inspection = !isForbidden && !inspectQuery.isError ? (inspectQuery.data ?? null) : null;

  const currentApprovalKey =
    inspection?.canConfirm && !inspectQuery.isFetching
      ? `${scopeKey}:${inspection.settingsGeneration}:${inspectQuery.dataUpdatedAt}`
      : null;
  const confirmedForCurrent = currentApprovalKey !== null && approvedKey === currentApprovalKey;

  const handleRecheck = () => {
    setApprovedKey(null);
    setSubmitFailure(null);
    void inspectQuery.refetch();
  };

  const handleClose = () => {
    void queryClient.cancelQueries({ queryKey });
    onClose();
  };

  const handleConfirm = async () => {
    if (!recoveryApi || !inspection?.canConfirm) return;
    if (!confirmedForCurrent || submitInFlightRef.current) return;
    const expectedGeneration = inspection.settingsGeneration;
    const expectedScope = scopeKeyRef.current;
    submitInFlightRef.current = true;
    setSubmitting(true);
    setSubmitFailure(null);
    try {
      await recoveryApi.confirm({
        confirm: true,
        expectedGeneration,
      });
      if (!mountedRef.current || scopeKeyRef.current !== expectedScope) return;
      recoveredRef.current = true;
      setApprovedKey(null);
      onRecovered?.();
      onClose();
    } catch (error) {
      if (!mountedRef.current || scopeKeyRef.current !== expectedScope) return;
      const parsed = formatRecoveryError(error, isKo);
      setApprovedKey(null);
      setSubmitFailure({
        scope: expectedScope,
        forbidden: parsed.forbidden,
        message: parsed.message,
      });
      if (!parsed.forbidden) {
        void inspectQuery.refetch();
      }
    } finally {
      submitInFlightRef.current = false;
      if (mountedRef.current) setSubmitting(false);
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) handleClose();
      }}
    >
      <DialogContent
        ref={bindContentRef}
        className="max-h-[88dvh] overflow-y-auto scroll-thin"
        onCloseAutoFocus={(event) => {
          const target = recoveredRef.current
            ? (recoveredFocusTarget?.() ?? focusTarget())
            : focusTarget();
          if (target?.isConnected) {
            event.preventDefault();
            target.focus();
          }
        }}
      >
        <DialogHeader>
          <DialogTitle className="pr-[var(--s7u)] text-left">{details.label}</DialogTitle>
          <DialogDescription className="select-text text-left whitespace-pre-wrap wrap-anywhere">
            {details.message}
          </DialogDescription>
        </DialogHeader>
        {recoveryApi && (
          <div
            data-testid="install-origin-recovery-section"
            className="mt-2 flex flex-col gap-3 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-3 text-xs"
          >
            {inspectQuery.isPending && !isForbidden && (
              <p
                role="status"
                data-testid="install-origin-recovery-loading"
                className="text-[var(--fg2)]"
              >
                {isKo
                  ? "소유자 설치 출처 복구 상태를 확인하고 있습니다..."
                  : "Checking owner installation origin recovery state..."}
              </p>
            )}
            {isForbidden && forbiddenMessage && (
              <p
                role="alert"
                data-testid="install-origin-recovery-forbidden"
                className="text-[var(--failed)]"
              >
                {forbiddenMessage}
              </p>
            )}
            {!isForbidden && inspectError && (
              <div className="flex flex-col gap-2" data-testid="install-origin-recovery-error">
                <p role="alert" className="text-[var(--failed)]">
                  {inspectError.message}
                </p>
                <div className="flex justify-end">
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid="install-origin-recheck-btn"
                    onClick={handleRecheck}
                  >
                    {isKo ? "다시 확인" : "Recheck"}
                  </Button>
                </div>
              </div>
            )}
            {inspection && (
              <>
                <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-[length:var(--t-2xs)]">
                  <dt className="text-[var(--fg3)]">{isKo ? "설치 출처" : "Origin"}</dt>
                  <dd className="font-mono text-[var(--fg)] wrap-anywhere">{inspection.origin}</dd>
                  <dt className="text-[var(--fg3)]">{isKo ? "설정 세대" : "Generation"}</dt>
                  <dd
                    data-testid="install-origin-generation"
                    className="font-mono text-[var(--fg)] tabular-nums"
                  >
                    {inspection.settingsGeneration}
                  </dd>
                  <dt className="text-[var(--fg3)]">{isKo ? "영향 범위" : "Scope"}</dt>
                  <dd className="text-[var(--fg2)] tabular-nums">
                    {isKo
                      ? `대화 ${inspection.counts.sessions}개 · 자동화 ${inspection.counts.enabledAutomations}개 · 대기 재개 ${inspection.counts.pendingLimitResumes}건`
                      : `${inspection.counts.sessions} chats · ${inspection.counts.enabledAutomations} automations · ${inspection.counts.pendingLimitResumes} pending resumes`}
                  </dd>
                </dl>
                {activeFailure && !activeFailure.forbidden && (
                  <p
                    role="alert"
                    data-testid="install-origin-submit-error"
                    className="text-[var(--failed)]"
                  >
                    {activeFailure.message}
                  </p>
                )}
                {!inspection.canConfirm ? (
                  <div
                    className="flex flex-col gap-2"
                    data-testid="install-origin-recovery-blocked"
                  >
                    <p role="status" className="text-[var(--fg2)]">
                      {inspection.blockedReason ??
                        (isKo
                          ? "지금 상태에서는 바로 복구할 수 없어요."
                          : "Recovery cannot be confirmed in the current state.")}
                    </p>
                    <div className="flex justify-end gap-2">
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        data-testid="install-origin-recheck-btn"
                        onClick={handleRecheck}
                      >
                        {isKo ? "최신 상태 확인" : "Refresh state"}
                      </Button>
                    </div>
                  </div>
                ) : (
                  <div className="flex flex-col gap-3">
                    <label className="flex cursor-pointer items-start gap-2 rounded-[var(--r-sm)] bg-[var(--s2)] px-2.5 py-2 text-[var(--fg)]">
                      <input
                        type="checkbox"
                        data-testid="install-origin-confirm-checkbox"
                        checked={confirmedForCurrent}
                        disabled={submitting || inspectQuery.isFetching}
                        onChange={(event) =>
                          setApprovedKey(event.target.checked ? currentApprovalKey : null)
                        }
                        className="mt-0.5 shrink-0"
                      />
                      <span className="leading-snug">
                        {isKo
                          ? "이 설치 출처의 소유자 복구를 직접 확인합니다. 복구 후 작성 중인 초안과 첨부는 유지되며 자동 전송되지 않습니다."
                          : "I confirm owner recovery for this installation origin. My draft and attachments stay intact without auto-sending."}
                      </span>
                    </label>
                    <div className="flex flex-wrap items-center justify-end gap-2">
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        disabled={submitting}
                        data-testid="install-origin-cancel-btn"
                        onClick={handleClose}
                      >
                        {isKo ? "취소" : "Cancel"}
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        disabled={submitting || inspectQuery.isFetching}
                        data-testid="install-origin-recheck-btn"
                        onClick={handleRecheck}
                      >
                        {isKo ? "다시 확인" : "Recheck"}
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        variant="action"
                        disabled={!confirmedForCurrent || submitting || inspectQuery.isFetching}
                        data-testid="install-origin-confirm-btn"
                        onClick={() => void handleConfirm()}
                      >
                        {submitting
                          ? isKo
                            ? "복구 중..."
                            : "Recovering..."
                          : isKo
                            ? "설치 출처 확인 및 복구"
                            : "Confirm recovery"}
                      </Button>
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}

export function DraftPolicyNotice({
  policy,
  sending,
  onSelect,
  detailsRef,
  onDetails,
}: {
  policy: DraftPolicy;
  detailsRef: Ref<HTMLButtonElement>;
  onDetails: (details: PolicyDetails) => void;
  sending: boolean;
  onSelect: (candidate: DraftPolicy["candidates"][number]) => void;
}) {
  const { t } = useI18n();
  const { message, decision, candidates, pending, refresh } = policy;
  if (!message) return null;
  const originUnknown = decision?.code === "install_origin_unknown" && decision.reason === message;
  const showDetails = originUnknown || message.length > 120 || /\S{48}/u.test(message);
  const summary = originUnknown
    ? t("newSession.installOrigin")
    : showDetails
      ? t(policy.denied ? "newSession.modelDenied" : "newSession.sendBlocked")
      : message;
  const label = originUnknown ? t("newSession.recovery") : t("newSession.showDetails");

  return (
    <div
      data-testid="draft-policy"
      className="draft-policy flex flex-wrap items-center gap-x-[var(--s2u)] px-[var(--s3u)] text-xs"
    >
      <span role="status" className="min-w-0 py-[var(--s1u)] wrap-anywhere text-[var(--fg2)]">
        {summary}
      </span>
      <div className="ml-auto flex max-w-full flex-wrap justify-end gap-[var(--s1u)]">
        {showDetails && (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            aria-haspopup="dialog"
            ref={detailsRef}
            onClick={() => onDetails({ message, label, originUnknown })}
          >
            {label}
          </Button>
        )}
        <Button type="button" size="sm" variant="ghost" disabled={pending} onClick={refresh}>
          {t("newSession.recheck")}
        </Button>
      </div>
      {candidates.length > 0 && (
        <div className="flex w-full flex-wrap gap-[var(--s2u)] py-[var(--s1u)]">
          {candidates.map((candidate) => (
            <button
              key={JSON.stringify([candidate.provider, candidate.account, candidate.model])}
              type="button"
              className="chip min-h-[var(--sz-control-md)] max-w-full wrap-anywhere text-left"
              disabled={sending}
              onClick={() => onSelect(candidate)}
            >
              {candidate.provider} · {candidate.model} · {candidate.account}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

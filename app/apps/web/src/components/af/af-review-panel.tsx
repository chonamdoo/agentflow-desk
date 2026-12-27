import type {
  AfBoardRunReview,
  AfReviewDeclaredSlot,
  AfReviewPreflightSummary,
  AfReviewStatusResponse,
  AfReviewUnit,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useCallback, useMemo, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useOptionalSnapshotData } from "@/lib/queries";

const REASON_LABELS: Record<string, string> = {
  not_pinned: "kit에 고정되지 않음",
  no_launcher: "실행기 없음",
  no_backend: "샌드박스 백엔드 없음",
  no_credential: "인증 수단 없음",
  logged_out: "로그인 필요",
  disabled: "설정에서 꺼짐",
  unknown: "상태 알 수 없음",
};

const EFFORT_OPTIONS = ["low", "medium", "high", "xhigh"];

export function formatAfReviewStageSummary(
  status: AfReviewStatusResponse | null | undefined,
): string {
  if (!status?.supportsReviewConfig) return "";
  if (status.floor === "single" && status.usableCount <= 1) {
    return "· 단일 리뷰";
  }
  const slotText = status.declared.slots
    .map((s) => `${s.provider} ${s.model || "기본 모델"}`)
    .join(" + ");
  const parallel = status.declared.maxParallel || 1;
  return slotText ? `· 동시 ${parallel} · ${slotText}` : `· 동시 ${parallel}`;
}

export function formatAfReviewPreflightText(
  pf:
    | Pick<AfReviewPreflightSummary, "usableCount" | "drift" | "declared" | "floor">
    | null
    | undefined,
): string | null {
  if (!pf) return null;
  if (pf.usableCount === 0) {
    return "리뷰어 없이 시작할까요? 작업은 먼저 진행하고 리뷰 단계에서 대기합니다.";
  }
  if (pf.drift === "fewer") {
    return `저장된 ${pf.declared.slots.length}개 중 ${pf.usableCount}개만 쓸 수 있습니다.`;
  }
  if (pf.drift === "more") {
    return `지금은 ${pf.usableCount}개를 모두 쓸 수 있습니다.`;
  }
  return null;
}

function unitReasonLabel(unit: AfReviewUnit): string {
  if (unit.usable) return "사용 가능";
  return REASON_LABELS[unit.reason ?? "unknown"] ?? unit.reason ?? "사용 불가";
}

export function AfReviewPanel({
  projectId,
  status: externalStatus,
  onStatusChange,
  onNavigateSubscriptions,
}: {
  projectId: string | null;
  status?: AfReviewStatusResponse | null;
  onStatusChange?: (next: AfReviewStatusResponse) => void;
  onNavigateSubscriptions?: () => void;
}) {
  const client = useClient();
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const parallelReviewAvailable = isCapabilityAvailable(capabilities, "af.parallel_review");
  const effortMaxAvailable = isCapabilityAvailable(capabilities, "af.effort_max");
  const [internalStatus, setInternalStatus] = useState<AfReviewStatusResponse | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [confirmFloor, setConfirmFloor] = useState<"single" | "cross_provider" | null>(null);
  const [draftSlotsOverride, setDraftSlotsOverride] = useState<Record<
    string,
    { model: string; effort: string }
  > | null>(null);
  const [draftParallelOverride, setDraftParallelOverride] = useState<number | null>(null);

  const statusQuery = useQuery({
    queryKey: ["af", "review", "status", projectId],
    queryFn: () => client.getAfReviewStatus(projectId ?? "", { refresh: false }),
    enabled: parallelReviewAvailable && Boolean(projectId) && externalStatus === undefined,
  });

  const status =
    externalStatus !== undefined ? externalStatus : (internalStatus ?? statusQuery.data ?? null);
  const loading = refreshing || (externalStatus === undefined && statusQuery.isFetching);

  const baseSlotMap = useMemo(() => {
    const map: Record<string, { model: string; effort: string }> = {};
    for (const s of status?.declared.slots ?? []) {
      map[s.provider] = { model: s.model ?? "", effort: s.effort ?? "" };
    }
    return map;
  }, [status]);

  const draftSlots = draftSlotsOverride ?? baseSlotMap;
  const draftParallel = draftParallelOverride ?? (status?.declared.maxParallel || 1);

  const setDraftSlots = useCallback(
    (
      updater: (
        prev: Record<string, { model: string; effort: string }>,
      ) => Record<string, { model: string; effort: string }>,
    ) => {
      setDraftSlotsOverride((prev) => updater(prev ?? baseSlotMap));
    },
    [baseSlotMap],
  );
  const setDraftParallel = setDraftParallelOverride;

  const applyLoadedStatus = useCallback(
    (next: AfReviewStatusResponse) => {
      setInternalStatus(next);
      onStatusChange?.(next);
      setDraftSlotsOverride(null);
      setDraftParallelOverride(null);
    },
    [onStatusChange],
  );

  const fetchStatus = useCallback(
    async (refresh: boolean) => {
      if (!projectId) return;
      setRefreshing(true);
      setErrorMsg(null);
      try {
        const next = await client.getAfReviewStatus(projectId, { refresh });
        applyLoadedStatus(next);
      } catch (err) {
        setErrorMsg(err instanceof Error ? err.message : String(err));
      } finally {
        setRefreshing(false);
      }
    },
    [applyLoadedStatus, client, projectId],
  );

  const handleSaveConfig = async () => {
    if (!projectId || !status) return;
    const usableUnits = status.units.filter((u) => u.usable);
    const slots: AfReviewDeclaredSlot[] = usableUnits.slice(0, status.maxParallelCap).map((u) => {
      const cur = draftSlots[u.provider];
      const model = cur?.model.trim() || null;
      const effort = u.supportsEffort && cur?.effort.trim() ? cur.effort.trim() : null;
      return {
        provider: u.provider,
        ...(model ? { model } : {}),
        ...(effort ? { effort } : {}),
      };
    });
    if (slots.length === 0) return;
    setSaving(true);
    setErrorMsg(null);
    try {
      const res = await client.updateAfReviewConfig({
        projectId,
        slots,
        maxParallel: Math.min(draftParallel, slots.length),
      });
      applyLoadedStatus(res.status);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleConfirmFloor = async () => {
    if (!projectId || !confirmFloor) return;
    setSaving(true);
    setErrorMsg(null);
    try {
      const res = await client.setAfReviewFloor({
        projectId,
        floor: confirmFloor,
        confirm: true,
      });
      applyLoadedStatus(res.status);
      setConfirmFloor(null);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };

  if (!parallelReviewAvailable || !projectId) return null;

  return (
    <div
      data-testid="af-review-panel"
      className="space-y-2.5 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-2.5 text-xs"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="font-medium text-[var(--fg2)]">이 프로젝트의 모든 워크플로에 적용</span>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          disabled={loading}
          data-testid="af-review-refresh-status"
          onClick={() => void fetchStatus(true)}
          className="h-6 px-2 text-2xs"
        >
          <RefreshCw className="mr-1 size-3" />
          새로 고침
        </Button>
      </div>

      {status && (
        <div
          data-testid="af-review-subscription-summary"
          className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
        >
          쓸 수 있는 리뷰어 {status.usableCount} / 확인 시각{" "}
          <span className="font-mono">{status.checkedAt || "-"}</span>
        </div>
      )}

      {status && !status.supportsReviewConfig && (
        <div className="rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--sunk)] px-2.5 py-2 text-[length:var(--t-2xs)] text-[var(--needs)]">
          af를 갱신해야 합니다. (kit `afdesk/6` 필요, 읽기 전용 요약만 표시됩니다)
        </div>
      )}

      {status?.supportsReviewConfig && (
        <>
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">동시 실행 수</span>
            <button
              type="button"
              data-testid="af-review-parallel-1"
              onClick={() => setDraftParallel(1)}
              className={`chip cursor-pointer text-[length:var(--t-2xs)] ${
                draftParallel === 1 ? "border-[var(--ember)] text-[var(--fg)]" : "text-[var(--fg3)]"
              }`}
            >
              1
            </button>
            {status.usableCount >= 2 && (
              <button
                type="button"
                data-testid="af-review-parallel-2"
                onClick={() => setDraftParallel(2)}
                className={`chip cursor-pointer text-[length:var(--t-2xs)] ${
                  draftParallel === 2
                    ? "border-[var(--ember)] text-[var(--fg)]"
                    : "text-[var(--fg3)]"
                }`}
              >
                2
              </button>
            )}
          </div>

          <div className="space-y-2">
            {status.units.map((unit) => {
              const models = status.availableModels[unit.provider] ?? [];
              const cur = draftSlots[unit.provider] ?? { model: "", effort: "" };
              const showEffort =
                unit.supportsEffort && (status.supportsEffort[unit.provider] ?? true);
              const rawEffortList = models.find((m) => m.id === cur.model)?.efforts.length
                ? (models.find((m) => m.id === cur.model)?.efforts ?? EFFORT_OPTIONS)
                : EFFORT_OPTIONS;
              const effortList = effortMaxAvailable
                ? rawEffortList
                : rawEffortList.filter((level) => level !== "max");
              return (
                <div
                  key={unit.provider}
                  data-testid={`af-review-slot-${unit.provider}`}
                  className="space-y-1.5 rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--sunk)] p-2"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-mono font-semibold text-[var(--fg)]">
                      {unit.provider}
                    </span>
                    <Badge tone={unit.usable ? "done" : "needs"}>{unitReasonLabel(unit)}</Badge>
                  </div>
                  {unit.accountCount > 1 && (
                    <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      등록 계정 {unit.accountCount}개 ({unit.accountLabels.join(", ")})
                    </div>
                  )}
                  <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-2">
                    <select
                      data-testid={`af-review-slot-model-${unit.provider}`}
                      disabled={!unit.usable}
                      value={cur.model}
                      onChange={(e) =>
                        setDraftSlots((prev) => ({
                          ...prev,
                          [unit.provider]: { ...cur, model: e.target.value },
                        }))
                      }
                      className="in h-7 px-2 text-2xs"
                    >
                      <option value="">기본 모델</option>
                      {cur.model && !models.some((m) => m.id === cur.model) && (
                        <option value={cur.model}>{cur.model}</option>
                      )}
                      {models.map((m) => (
                        <option key={m.id} value={m.id}>
                          {m.label || m.id}
                        </option>
                      ))}
                    </select>
                    {showEffort && (
                      <select
                        data-testid={`af-review-slot-effort-${unit.provider}`}
                        disabled={!unit.usable}
                        value={cur.effort}
                        onChange={(e) =>
                          setDraftSlots((prev) => ({
                            ...prev,
                            [unit.provider]: { ...cur, effort: e.target.value },
                          }))
                        }
                        className="in h-7 px-2 text-2xs"
                      >
                        <option value="">기본 강도</option>
                        {effortList.map((eff) => (
                          <option key={eff} value={eff}>
                            {eff}
                          </option>
                        ))}
                      </select>
                    )}
                  </div>
                </div>
              );
            })}
          </div>

          {status.usableCount === 1 && (
            <div
              data-testid="af-review-degraded-notice"
              className="space-y-1.5 rounded-[var(--r-sm)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[var(--sunk)] p-2 text-[length:var(--t-2xs)]"
            >
              <div className="font-medium text-[var(--needs)]">
                교차 리뷰에는 구독 2개가 필요합니다
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                {onNavigateSubscriptions && (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={onNavigateSubscriptions}
                    className="h-6 px-2 text-2xs"
                  >
                    구독 추가
                  </Button>
                )}
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  data-testid="af-review-floor-toggle"
                  onClick={() =>
                    setConfirmFloor(status.floor === "single" ? "cross_provider" : "single")
                  }
                  className="h-6 px-2 text-2xs"
                >
                  {status.floor === "single" ? "교차 리뷰로 복원" : "단일 리뷰 허용"}
                </Button>
              </div>
              {confirmFloor && (
                <div className="flex items-center justify-between gap-2 rounded bg-[var(--s1)] p-1.5">
                  <span>
                    {confirmFloor === "single"
                      ? "이 프로젝트의 리뷰 하한을 단일 리뷰(1명)로 변경할까요?"
                      : "이 프로젝트의 리뷰 하한을 교차 리뷰(2명)로 되돌릴까요?"}
                  </span>
                  <Button
                    type="button"
                    size="sm"
                    disabled={saving}
                    onClick={() => void handleConfirmFloor()}
                    className="h-6 px-2 text-2xs"
                  >
                    확인
                  </Button>
                </div>
              )}
            </div>
          )}

          <div className="flex justify-end">
            <Button
              type="button"
              size="sm"
              disabled={saving || status.usableCount === 0}
              onClick={() => void handleSaveConfig()}
              className="h-7 px-2.5 text-2xs"
            >
              리뷰 설정 저장
            </Button>
          </div>
        </>
      )}

      {errorMsg && (
        <div className="text-[length:var(--t-2xs)] text-[var(--failed)]">{errorMsg}</div>
      )}
    </div>
  );
}

export function AfRunReviewersView({ review }: { review: AfBoardRunReview | null | undefined }) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  if (!isCapabilityAvailable(capabilities, "af.parallel_review") || !review) return null;
  return (
    <div
      data-testid="af-run-reviewers"
      className="mt-2 flex flex-wrap items-center gap-1.5 text-2xs"
    >
      {review.independence === "single" && (
        <Badge tone="needs" data-testid="af-run-review-independence">
          단일 리뷰
        </Badge>
      )}
      {review.slots.map((slot, idx) => (
        <span
          key={`${slot.reviewer}-${slot.seq ?? idx}`}
          className="chip py-0.5 font-mono text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          {slot.reviewer}
          {slot.model_requested ? ` ${slot.model_requested}` : ""}
          {slot.model_observed && slot.model_observed !== slot.model_requested
            ? `→${slot.model_observed}`
            : ""}
          {slot.effort ? ` (${slot.effort})` : ""}
          {slot.verdict ? `: ${slot.verdict}` : ""}
        </span>
      ))}
    </div>
  );
}

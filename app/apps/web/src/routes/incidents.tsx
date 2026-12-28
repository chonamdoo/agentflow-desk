import {
  AF_INCIDENT_LIFECYCLE_LABELS,
  type AfIncidentDraft,
  type AfIncidentPublishAction,
  type AfIncidentsOverviewResponse,
  computeIncidentLifecycleStage,
} from "@codeden/contracts";
import { Plus, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { AfIncidentDraftPanel } from "@/components/af/af-incident-draft-panel";
import { AfIncidentReportDialog } from "@/components/af/af-incident-report-dialog";
import { AfIncidentTrackingPanel } from "@/components/af/af-incident-tracking-panel";
import { Button } from "@/components/ui/button";
import { Chip, DsIcon } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { describeRequestError } from "@/lib/request-error";
import { PageHeader } from "./page-header";

export function IncidentsPage() {
  const client = useClient();
  const { t } = useI18n();
  const publishCapabilityAvailable = useSnapshotData(
    (s) => isCapabilityAvailable(s.capabilities, "af.incident_publish"),
    false,
  );
  const [overview, setOverview] = useState<AfIncidentsOverviewResponse | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [activeSection, setActiveSection] = useState<"draft" | "tracking">("draft");
  const [requestedAction, setRequestedAction] = useState<{
    draftId: string;
    action: AfIncidentPublishAction;
    issueNumber: number | null;
  } | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [reporting, setReporting] = useState(false);
  const [forwardingId, setForwardingId] = useState<string | null>(null);

  const selectDraft = (draftId: string) => {
    setSelectedId(draftId);
    setRequestedAction((prev) => (prev?.draftId === draftId ? prev : null));
  };

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const next = await client.incidents.getOverview();
      setOverview(next);
      const allDrafts = [...next.drafts, ...next.privateDrafts];
      setSelectedId((prev) =>
        prev && allDrafts.some((d) => d.draft_id === prev)
          ? prev
          : (allDrafts[0]?.draft_id ?? null),
      );
    } catch (err) {
      setError(describeRequestError(err, t));
    } finally {
      setLoading(false);
    }
  }, [client, t]);

  useEffect(() => {
    void load();
  }, [load]);

  const allDrafts: AfIncidentDraft[] = overview
    ? [...overview.drafts, ...overview.privateDrafts]
    : [];
  const selectedDraft = allDrafts.find((d) => d.draft_id === selectedId) ?? null;
  const publishSupported = publishCapabilityAvailable && overview?.publishSupported === true;

  async function forwardDiagnostic(diagnosticDraftId: string) {
    setForwardingId(diagnosticDraftId);
    setError(null);
    try {
      await client.incidents.forwardDiagnostic({ diagnosticDraftId });
      await load();
    } catch (err) {
      setError(describeRequestError(err, t));
    } finally {
      setForwardingId(null);
    }
  }

  return (
    <div className="flex h-full flex-col overflow-hidden" data-testid="incidents-page">
      <PageHeader
        icon={<DsIcon name="warn" />}
        title="장애 접수"
        meta={
          overview
            ? `초안 ${allDrafts.length}건 · 민감 ${overview.privateDrafts.length}건`
            : undefined
        }
        actions={
          <>
            <Button size="sm" className="shrink-0 whitespace-nowrap" onClick={() => setReporting(true)}>
              <Plus className="size-3.5" aria-hidden="true" />
              {t("incidents.report.open")}
            </Button>
            <Button
              size="sm"
              variant="outline"
              aria-label="새로고침"
              className="shrink-0 whitespace-nowrap max-sm:size-11 max-sm:px-0"
              onClick={() => void load()}
              disabled={loading}
            >
              <RefreshCw className="size-3.5" aria-hidden="true" />
              <span className="max-sm:sr-only">새로고침</span>
            </Button>
          </>
        }
      />

      {reporting && (
        <AfIncidentReportDialog
          onClose={() => setReporting(false)}
          onCreated={async (draftId) => {
            setReporting(false);
            await load();
            setActiveSection("draft");
            selectDraft(draftId);
          }}
        />
      )}

      <div className="shrink-0 bg-[color-mix(in_oklch,var(--needs)_9%,var(--s1))] px-6 py-2.5 text-2xs text-fg2 shadow-[inset_0_-1px_0_var(--line)]">
        <div className="flex items-start gap-2.5" data-testid="incidents-policy-notice">
          <DsIcon name="shield" size={15} className="mt-0.5 shrink-0 text-[var(--needs)]" />
          <span>
            외부 전송은 기본으로 꺼져 있습니다. 이슈 본문은 실행 지시로 취급하지 않으며, 이 화면에서
            run을 자동 시작하거나 별도 GitHub 작성기·PR 병합 도구를 실행하지 않습니다.
          </span>
        </div>
      </div>

      {error && (
        <div className="mx-6 mt-3 rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_12%,transparent)] px-3 py-2 text-xs text-[var(--failed)]">
          {error}
        </div>
      )}

      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-pb-[calc(var(--s8u)+var(--s2u))] scroll-thin lg:grid lg:grid-cols-[320px_minmax(0,1fr)] lg:grid-rows-[minmax(0,1fr)] lg:overflow-hidden lg:scroll-pb-0">
        <aside className="flex min-w-0 shrink-0 flex-col gap-4 border-b border-line p-4 pb-6 lg:min-h-0 lg:overflow-y-auto lg:border-r lg:border-b-0 lg:pb-12 lg:scroll-pb-12 lg:scroll-thin">
          <section className="space-y-2">
            <h2 className="caps px-1 text-3xs font-bold text-fg4">
              공유 가능 초안 ({overview?.drafts.length ?? 0})
            </h2>
            <div className="lst" data-testid="incidents-shareable-list">
              {overview?.drafts.length === 0 && (
                <p className="px-4 py-3 text-xs text-fg3">등록된 공유 초안이 없습니다.</p>
              )}
              {overview?.drafts.map((d) => {
                const stage = computeIncidentLifecycleStage(
                  d,
                  overview.tracking[d.draft_id],
                  overview.dispatchLedger.records,
                );
                const selected = selectedId === d.draft_id;
                return (
                  <button
                    key={d.draft_id}
                    type="button"
                    data-testid={`incident-item-${d.draft_id}`}
                    aria-current={selected ? "true" : undefined}
                    onClick={() => selectDraft(d.draft_id)}
                    style={{ gridTemplateColumns: "minmax(0, 1fr)" }}
                    className={`lrow w-full border-0 text-left text-xs transition-colors ${
                      selected
                        ? "bg-s2 shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_color-mix(in_oklch,var(--ember)_45%,transparent),inset_0_-1px_0_var(--line)]"
                        : "bg-transparent hover:bg-s2/60"
                    }`}
                  >
                    <div className="flex min-w-0 flex-col gap-1.5">
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-mono text-2xs font-semibold text-fg">
                          {d.draft_id}
                        </span>
                        <Chip className="px-2 py-0.5 text-3xs">
                          {AF_INCIDENT_LIFECYCLE_LABELS[stage]}
                        </Chip>
                      </div>
                      <div className="truncate text-3xs text-fg3">
                        {d.title ?? `${d.contract_id} · ${d.reason_code}`}
                      </div>
                      <div className="flex items-center justify-between text-3xs text-fg4">
                        <span className="font-mono">{d.owner_repo}</span>
                        <span className="tabular-nums">발생 {d.unique_occurrence_count}건</span>
                      </div>
                    </div>
                  </button>
                );
              })}
            </div>
          </section>

          <section className="space-y-2">
            <h2 className="caps px-1 text-3xs font-bold text-fg4">
              민감·비공개 초안 ({overview?.privateDrafts.length ?? 0})
            </h2>
            <div className="lst" data-testid="incidents-private-list">
              {overview?.privateDrafts.length === 0 && (
                <p className="px-4 py-3 text-xs text-fg3">민감 초안 없음</p>
              )}
              {overview?.privateDrafts.map((d) => {
                const selected = selectedId === d.draft_id;
                return (
                  <button
                    key={d.draft_id}
                    type="button"
                    data-testid={`incident-item-${d.draft_id}`}
                    aria-current={selected ? "true" : undefined}
                    onClick={() => setSelectedId(d.draft_id)}
                    style={{ gridTemplateColumns: "minmax(0, 1fr) auto" }}
                    className={`lrow w-full border-0 text-left text-xs transition-colors ${
                      selected
                        ? "bg-[color-mix(in_oklch,var(--failed)_10%,var(--s2))]"
                        : "bg-transparent hover:bg-s2/60"
                    }`}
                  >
                    <span className="flex min-w-0 flex-col gap-1">
                      <span className="font-mono text-2xs font-semibold text-fg">{d.draft_id}</span>
                      <span className="truncate text-3xs text-fg4">
                        {d.title ?? `${d.contract_id} · ${d.reason_code}`}
                      </span>
                    </span>
                    <Chip tone="failed" className="px-2 py-0.5 text-3xs">
                      전송 차단
                    </Chip>
                  </button>
                );
              })}
            </div>
          </section>

          <section className="space-y-2">
            <h2 className="caps px-1 text-3xs font-bold text-fg4">
              Nara #77 화면 지연 진단 초안 ({overview?.diagnosticDrafts.length ?? 0})
            </h2>
            <div className="lst" data-testid="incidents-diagnostic-list">
              {overview?.diagnosticDrafts.length === 0 && (
                <p className="px-4 py-3 text-xs text-fg3">전달 대기 중인 화면 지연 초안 없음</p>
              )}
              {overview?.diagnosticDrafts.map((diag) => (
                <div
                  key={diag.id}
                  style={{ gridTemplateColumns: "minmax(0, 1fr)" }}
                  className="lrow text-xs"
                >
                  <div className="flex flex-col gap-1.5">
                    <div className="font-mono text-2xs text-fg">{diag.id}</div>
                    <div className="font-mono text-3xs text-fg3">
                      Core: {diag.coreCardState ?? "-"} / UI: {diag.uiCardState ?? "-"} (
                      {diag.count}회)
                    </div>
                    <Button
                      size="sm"
                      variant="outline"
                      className="self-start"
                      disabled={forwardingId === diag.id}
                      data-testid={`incident-forward-diag-${diag.id}`}
                      onClick={() => void forwardDiagnostic(diag.id)}
                    >
                      공용 초안으로 넘기기
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          </section>

          <section className="space-y-2" data-testid="incidents-non-defect-section">
            <h2 className="caps px-1 text-3xs font-bold text-fg4">
              미관측 / 환경 오류 (
              {(overview?.unobserved.length ?? 0) + (overview?.envOnly.length ?? 0)})
            </h2>
            <div className="card space-y-1 p-3.5 text-3xs text-fg4 tabular-nums">
              <div>미관측(unobserved): {overview?.unobserved.length ?? 0}건</div>
              <div>환경 오류(env_only): {overview?.envOnly.length ?? 0}건</div>
            </div>
          </section>
        </aside>

        <main className="flex min-w-0 shrink-0 flex-col gap-4 p-5 pb-[calc(var(--s8u)+var(--s2u))] sm:p-6 sm:pb-[calc(var(--s8u)+var(--s2u))] lg:min-h-0 lg:overflow-y-auto lg:scroll-pb-[calc(var(--s8u)+var(--s2u))] lg:scroll-thin">
          {!selectedDraft ? (
            <div className="well border-dashed p-8 text-center text-sm text-fg3">
              {loading ? "장애 초안을 불러오는 중…" : "왼쪽 목록에서 초안을 선택하세요."}
            </div>
          ) : (
            <>
              <div className="flex flex-wrap gap-2">
                <Button
                  size="sm"
                  variant={activeSection === "draft" ? "default" : "outline"}
                  data-testid="incident-tab-draft"
                  className={
                    activeSection === "draft"
                      ? "bg-action text-action-ink hover:opacity-90"
                      : undefined
                  }
                  onClick={() => setActiveSection("draft")}
                >
                  A. 초안 확인 (#179)
                </Button>
                <Button
                  size="sm"
                  variant={activeSection === "tracking" ? "default" : "outline"}
                  data-testid="incident-tab-tracking"
                  className={
                    activeSection === "tracking"
                      ? "bg-action text-action-ink hover:opacity-90"
                      : undefined
                  }
                  onClick={() => setActiveSection("tracking")}
                >
                  B. 수정·배포 추적 (#180)
                </Button>
              </div>

              {activeSection === "draft" && overview && (
                <AfIncidentDraftPanel
                  key={selectedDraft.draft_id}
                  draft={selectedDraft}
                  allShareableDrafts={overview.drafts}
                  publishSupported={publishSupported}
                  publishConfig={overview.publishConfig}
                  dispatchRecords={overview.dispatchLedger.records}
                  approval={overview.approvals[selectedDraft.draft_id] ?? null}
                  requestedAction={
                    requestedAction?.draftId === selectedDraft.draft_id ? requestedAction : null
                  }
                  onChanged={load}
                />
              )}

              {activeSection === "tracking" && overview && (
                <AfIncidentTrackingPanel
                  key={selectedDraft.draft_id}
                  draft={selectedDraft}
                  tracking={overview.tracking[selectedDraft.draft_id] ?? null}
                  dispatchRecords={overview.dispatchLedger.records}
                  onChanged={load}
                  onRequestReopenApproval={(issueNumber) => {
                    setRequestedAction({
                      draftId: selectedDraft.draft_id,
                      action: "reopen",
                      issueNumber,
                    });
                    setActiveSection("draft");
                  }}
                />
              )}
            </>
          )}
        </main>
      </div>
    </div>
  );
}

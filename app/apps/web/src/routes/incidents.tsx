import {
  AF_INCIDENT_LIFECYCLE_LABELS,
  type AfIncidentDraft,
  type AfIncidentPublishAction,
  type AfIncidentsOverviewResponse,
  computeIncidentLifecycleStage,
} from "@codeden/contracts";
import { RefreshCw, ShieldAlert } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { AfIncidentDraftPanel } from "@/components/af/af-incident-draft-panel";
import { AfIncidentTrackingPanel } from "@/components/af/af-incident-tracking-panel";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { PageHeader } from "./page-header";

export function IncidentsPage() {
  const client = useClient();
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
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [client]);

  useEffect(() => {
    void load();
  }, [load]);

  const allDrafts: AfIncidentDraft[] = overview
    ? [...overview.drafts, ...overview.privateDrafts]
    : [];
  const selectedDraft = allDrafts.find((d) => d.draft_id === selectedId) ?? null;

  async function forwardDiagnostic(diagnosticDraftId: string) {
    setForwardingId(diagnosticDraftId);
    setError(null);
    try {
      await client.incidents.forwardDiagnostic({ diagnosticDraftId });
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setForwardingId(null);
    }
  }

  return (
    <div className="flex h-full flex-col overflow-hidden" data-testid="incidents-page">
      <PageHeader
        title="Incidents"
        actions={
          <Button size="sm" variant="outline" onClick={() => void load()} disabled={loading}>
            <RefreshCw className="mr-1.5 size-3.5" />
            새로고침
          </Button>
        }
      />

      <div className="border-b border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_28%,var(--line,var(--border)))] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_9%,var(--s1,var(--card)))] px-6 py-2.5 text-xs text-[var(--fg2,var(--foreground))]">
        <div className="flex items-center gap-2" data-testid="incidents-policy-notice">
          <ShieldAlert className="size-4 shrink-0 text-[var(--needs,var(--status-waiting))]" />
          <span>
            외부 전송은 기본으로 꺼져 있습니다. 이슈 본문은 실행 지시로 취급하지 않으며, 이 화면에서
            run을 자동 시작하거나 별도 GitHub 작성기·PR 병합 도구를 실행하지 않습니다.
          </span>
        </div>
      </div>

      {error && (
        <div className="mx-6 mt-3 rounded-lg border border-[color-mix(in_oklch,var(--failed,var(--status-failed))_40%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_12%,transparent)] px-3 py-2 text-xs text-[var(--failed,var(--status-failed))]">
          {error}
        </div>
      )}

      <div className="grid min-h-0 flex-1 grid-cols-1 gap-4 overflow-auto p-6 lg:grid-cols-[320px_1fr]">
        <aside className="flex flex-col gap-4">
          <section className="rounded-xl border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]">
            <h2 className="text-3xs font-semibold uppercase tracking-[0.06em] text-[var(--fg4,var(--muted-foreground))]">
              공유 가능 초안 ({overview?.drafts.length ?? 0})
            </h2>
            <div className="mt-2 flex flex-col gap-1.5" data-testid="incidents-shareable-list">
              {overview?.drafts.length === 0 && (
                <p className="text-xs text-[var(--fg3,var(--muted-foreground))]">
                  등록된 공유 초안이 없습니다.
                </p>
              )}
              {overview?.drafts.map((d) => {
                const stage = computeIncidentLifecycleStage(
                  d,
                  overview.tracking[d.draft_id],
                  overview.dispatchLedger.records,
                );
                return (
                  <button
                    key={d.draft_id}
                    type="button"
                    data-testid={`incident-item-${d.draft_id}`}
                    onClick={() => selectDraft(d.draft_id)}
                    className={`flex flex-col gap-1 rounded-lg border px-2.5 py-2 text-left text-xs transition-all ${
                      selectedId === d.draft_id
                        ? "border-[color-mix(in_oklch,var(--ember,var(--primary))_48%,transparent)] bg-[var(--s2,var(--muted))] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]"
                        : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]/40 hover:bg-[var(--s2,var(--muted))]/60"
                    }`}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-mono font-semibold text-[var(--fg,var(--foreground))]">
                        {d.draft_id}
                      </span>
                      <span className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-2 py-0.5 text-[10px] font-medium text-[var(--fg2,var(--foreground))]">
                        {AF_INCIDENT_LIFECYCLE_LABELS[stage]}
                      </span>
                    </div>
                    <div className="truncate text-[var(--fg3,var(--muted-foreground))]">
                      {d.contract_id} · {d.reason_code}
                    </div>
                    <div className="flex items-center justify-between text-[11px] text-[var(--fg4,var(--muted-foreground))]">
                      <span className="font-mono">{d.owner_repo}</span>
                      <span className="tabular-nums">발생 {d.unique_occurrence_count}건</span>
                    </div>
                  </button>
                );
              })}
            </div>
          </section>

          <section className="rounded-xl border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]">
            <h2 className="text-3xs font-semibold uppercase tracking-[0.06em] text-[var(--fg4,var(--muted-foreground))]">
              민감·비공개 초안 ({overview?.privateDrafts.length ?? 0})
            </h2>
            <div className="mt-2 flex flex-col gap-1.5" data-testid="incidents-private-list">
              {overview?.privateDrafts.length === 0 && (
                <p className="text-xs text-[var(--fg3,var(--muted-foreground))]">민감 초안 없음</p>
              )}
              {overview?.privateDrafts.map((d) => (
                <button
                  key={d.draft_id}
                  type="button"
                  data-testid={`incident-item-${d.draft_id}`}
                  onClick={() => setSelectedId(d.draft_id)}
                  className={`flex flex-col gap-1 rounded-lg border px-2.5 py-2 text-left text-xs transition-all ${
                    selectedId === d.draft_id
                      ? "border-[color-mix(in_oklch,var(--failed,var(--status-failed))_55%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_10%,var(--s2,var(--card)))]"
                      : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]/40 hover:bg-[var(--s2,var(--muted))]/60"
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-mono font-semibold text-[var(--fg,var(--foreground))]">
                      {d.draft_id}
                    </span>
                    <span className="rounded-full border border-[color-mix(in_oklch,var(--failed,var(--status-failed))_38%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_14%,transparent)] px-2 py-0.5 text-[10px] font-medium text-[var(--failed,var(--status-failed))]">
                      전송 차단
                    </span>
                  </div>
                  <div className="truncate text-[var(--fg3,var(--muted-foreground))]">
                    {d.contract_id} · {d.reason_code}
                  </div>
                </button>
              ))}
            </div>
          </section>

          <section className="rounded-xl border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]">
            <h2 className="text-3xs font-semibold uppercase tracking-[0.06em] text-[var(--fg4,var(--muted-foreground))]">
              Desk #77 화면 지연 진단 초안 ({overview?.diagnosticDrafts.length ?? 0})
            </h2>
            <div className="mt-2 flex flex-col gap-1.5" data-testid="incidents-diagnostic-list">
              {overview?.diagnosticDrafts.length === 0 && (
                <p className="text-xs text-[var(--fg3,var(--muted-foreground))]">
                  전달 대기 중인 화면 지연 초안 없음
                </p>
              )}
              {overview?.diagnosticDrafts.map((diag) => (
                <div
                  key={diag.id}
                  className="flex flex-col gap-1.5 rounded-lg border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]/50 p-2.5 text-xs"
                >
                  <div className="font-mono text-[11px] text-[var(--fg,var(--foreground))]">
                    {diag.id}
                  </div>
                  <div className="font-mono text-2xs text-[var(--fg3,var(--muted-foreground))]">
                    Core: {diag.coreCardState ?? "-"} / UI: {diag.uiCardState ?? "-"} ({diag.count}
                    회)
                  </div>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={forwardingId === diag.id}
                    data-testid={`incident-forward-diag-${diag.id}`}
                    onClick={() => void forwardDiagnostic(diag.id)}
                  >
                    공용 초안으로 넘기기
                  </Button>
                </div>
              ))}
            </div>
          </section>

          <section
            className="rounded-xl border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]"
            data-testid="incidents-non-defect-section"
          >
            <h2 className="text-3xs font-semibold uppercase tracking-[0.06em] text-[var(--fg4,var(--muted-foreground))]">
              미관측 / 환경 오류 (
              {(overview?.unobserved.length ?? 0) + (overview?.envOnly.length ?? 0)})
            </h2>
            <div className="mt-2 flex flex-col gap-1 text-xs tabular-nums text-[var(--fg3,var(--muted-foreground))]">
              <div>미관측(unobserved): {overview?.unobserved.length ?? 0}건</div>
              <div>환경 오류(env_only): {overview?.envOnly.length ?? 0}건</div>
            </div>
          </section>
        </aside>

        <main className="flex min-w-0 flex-col gap-4">
          {!selectedDraft ? (
            <div className="rounded-xl border border-dashed border-[var(--line-2,var(--border))] bg-[var(--sunk,var(--panel))] p-8 text-center text-sm text-[var(--fg3,var(--muted-foreground))]">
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
                      ? "bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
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
                      ? "bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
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
                  publishSupported={overview.publishSupported}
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

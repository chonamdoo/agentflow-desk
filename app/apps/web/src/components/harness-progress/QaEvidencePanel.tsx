import type {
  QaArtifactKind,
  QaEvidenceLayer,
  QaEvidenceRecord,
  QaVerdictStatus,
} from "@codeden/contracts";
import { AlertTriangle, FileText, Info, ShieldAlert, Smartphone } from "lucide-react";
import { useState } from "react";
import { cn } from "@/lib/utils";

const LAYER_LABELS: Readonly<Record<QaEvidenceLayer, string>> = {
  release_build: "릴리스 빌드",
  android_qa_observation: "Android QA 관찰",
  static_preflight: "정적 사전 점검",
  manual_verification: "수동 확인",
  store_decision: "스토어 결정",
};

const VERDICT_LABELS: Readonly<Record<QaVerdictStatus, string>> = {
  observed_valid: "관찰 기록됨 · 승인 아님",
  transition_unconfirmed: "전환 미확인",
  not_comparable: "비교 불가",
  build_unverified: "빌드 미확인",
  blocked_or_incomplete: "차단/범위 불완전",
  human_play_required: "사람 플레이 필요",
  superseded_previous_build: "이전 빌드",
  device_policy_rejected: "전용 단말/동의 미충족",
  unverified_source: "미확인 출처",
  user_reported_unverified: "사용자 보고(미확인)",
};

const ARTIFACT_KIND_NOTES: Readonly<Record<QaArtifactKind, string>> = {
  moru_screenshot_jpeg: "단말 스크린샷",
  moru_record_frames_png_strip: "PNG 프레임 모음 (영상 아님)",
  moru_ui_hierarchy_json: "UI 계층 스냅샷",
  moru_perf_gfxinfo_json: "패키지 gfxinfo 집계 (GPU 전체 추적 아님)",
  moru_baseline_compare_json: "기준 대비 픽셀/노드 비교",
  static_guard_summary_json: "단독 guard 요약",
  play_sentry_triage_json: "Play/Sentry 빌드 대조",
  manual_checklist_note: "사람 수동 확인 메모",
};

function verdictBadgeClass(status: QaVerdictStatus): string {
  if (status === "observed_valid") {
    return "border-border bg-muted/40 text-foreground";
  }
  if (
    status === "device_policy_rejected" ||
    status === "blocked_or_incomplete" ||
    status === "not_comparable"
  ) {
    return "border-status-failed/30 bg-status-failed/10 text-status-failed";
  }
  return "border-status-waiting/30 bg-status-waiting/10 text-status-waiting";
}

const SERVER_LIST_LIMIT = 500;

const ALL_LAYERS: readonly QaEvidenceLayer[] = [
  "release_build",
  "android_qa_observation",
  "static_preflight",
  "manual_verification",
  "store_decision",
];

export function QaEvidencePanel({
  records,
  className,
}: {
  records: readonly QaEvidenceRecord[];
  className?: string;
}) {
  const [selectedLayer, setSelectedLayer] = useState<QaEvidenceLayer | "all">("all");

  const visibleRecords =
    selectedLayer === "all" ? records : records.filter((record) => record.layer === selectedLayer);

  return (
    <section
      data-testid="qa-evidence-panel"
      className={cn(
        "space-y-3 rounded-xl border border-border bg-card p-3.5 text-foreground",
        className,
      )}
    >
      <header className="flex flex-wrap items-center gap-2 border-b border-border/60 pb-2.5">
        <Smartphone className="size-4 text-primary" />
        <h3 className="text-xs font-semibold">Mobile QA &amp; 심사 준비 자료</h3>
        <span
          data-testid="qa-non-approval-disclaimer"
          className="ml-auto inline-flex items-center gap-1 rounded border border-border/70 bg-muted/40 px-2 py-0.5 text-3xs text-muted-foreground"
        >
          <Info className="size-3" />
          관찰·참고 자료 전용 · 최종 완료 검증 및 스토어 승인 아님
        </span>
      </header>

      <fieldset aria-label="자료 계층 필터" className="flex min-w-0 flex-wrap gap-1.5">
        <button
          type="button"
          data-testid="qa-layer-filter-all"
          aria-pressed={selectedLayer === "all"}
          onClick={() => setSelectedLayer("all")}
          className={cn(
            "rounded-md border px-2 py-1 text-2xs font-medium transition-colors",
            selectedLayer === "all"
              ? "border-primary/40 bg-primary/10 text-primary"
              : "border-border bg-background/50 text-muted-foreground hover:text-foreground",
          )}
        >
          전체 ({records.length})
        </button>
        {ALL_LAYERS.map((layer) => {
          const count = records.filter((record) => record.layer === layer).length;
          return (
            <button
              key={layer}
              type="button"
              data-testid={`qa-layer-filter-${layer}`}
              aria-pressed={selectedLayer === layer}
              onClick={() => setSelectedLayer(layer)}
              className={cn(
                "rounded-md border px-2 py-1 text-2xs font-medium transition-colors",
                selectedLayer === layer
                  ? "border-primary/40 bg-primary/10 text-primary"
                  : "border-border bg-background/50 text-muted-foreground hover:text-foreground",
              )}
            >
              {LAYER_LABELS[layer]} ({count})
            </button>
          );
        })}
      </fieldset>

      {records.length >= SERVER_LIST_LIMIT && (
        <p data-testid="qa-evidence-limit-notice" className="text-2xs text-muted-foreground">
          최근 {SERVER_LIST_LIMIT}건까지만 불러옵니다. 더 오래된 자료는 이 목록에 없습니다.
        </p>
      )}

      {visibleRecords.length === 0 ? (
        <div className="rounded-lg border border-dashed border-border/70 px-3 py-4 text-center text-xs text-muted-foreground">
          {records.length === 0
            ? "등록된 관찰·심사 자료가 없습니다."
            : "이 계층에 등록된 자료가 없습니다."}
        </div>
      ) : (
        <div className="space-y-2.5">
          {visibleRecords.map((record) => (
            <article
              key={record.evidenceId}
              data-testid={`qa-evidence-card-${record.evidenceId}`}
              className="space-y-2 rounded-lg border border-border/70 bg-background/40 p-3"
            >
              <div className="flex flex-wrap items-center gap-2">
                <span className="rounded bg-secondary px-1.5 py-0.5 text-3xs font-medium text-secondary-foreground">
                  {LAYER_LABELS[record.layer]}
                </span>
                <span className="font-mono text-xs font-medium [overflow-wrap:anywhere]">
                  {record.build.packageName}
                </span>
                <span className="rounded border border-border/60 px-1.5 py-px font-mono text-3xs text-muted-foreground">
                  {record.build.buildVariant}
                  {record.build.versionCode !== null ? ` · vc ${record.build.versionCode}` : ""}
                </span>
                <span
                  data-testid={`qa-verdict-${record.evidenceId}`}
                  className={cn(
                    "ml-auto inline-flex items-center gap-1 rounded border px-1.5 py-0.5 text-3xs font-medium",
                    verdictBadgeClass(record.verdict.status),
                  )}
                >
                  {record.verdict.status === "observed_valid" ? (
                    <Info className="size-3" />
                  ) : record.verdict.status === "device_policy_rejected" ||
                    record.verdict.status === "blocked_or_incomplete" ? (
                    <ShieldAlert className="size-3" />
                  ) : (
                    <AlertTriangle className="size-3" />
                  )}
                  {VERDICT_LABELS[record.verdict.status]}
                </span>
              </div>

              {record.verdict.blockingAndIncompleteCoexist && (
                <div
                  data-testid={`qa-coexist-${record.evidenceId}`}
                  className="flex flex-wrap items-center gap-1.5 text-3xs"
                >
                  <span className="rounded border border-status-failed/40 bg-status-failed/10 px-1.5 py-0.5 font-medium text-status-failed">
                    차단 발견
                  </span>
                  <span className="rounded border border-status-waiting/40 bg-status-waiting/10 px-1.5 py-0.5 font-medium text-status-waiting">
                    범위 불완전
                  </span>
                </div>
              )}

              <div className="grid grid-cols-1 gap-1 text-2xs text-muted-foreground sm:grid-cols-2">
                <div className="min-w-0">
                  <span>제출된 소스 커밋: </span>
                  <span className="font-mono text-foreground">
                    {record.build.sourceCommitSha
                      ? record.build.sourceCommitSha.slice(0, 12)
                      : "빌드 미확인"}
                  </span>
                </div>
                {record.device && (
                  <div className="min-w-0">
                    <span>단말 별칭: </span>
                    <span className="font-mono text-foreground [overflow-wrap:anywhere]">
                      {record.device.deviceAlias}
                    </span>
                  </div>
                )}
              </div>

              {record.manualVerification && (
                <div
                  data-testid={`qa-manual-target-${record.evidenceId}`}
                  className="rounded border border-border/60 bg-muted/40 px-2 py-1.5 text-2xs text-muted-foreground"
                >
                  <p>
                    수동 확인에 적힌 대상: 커밋{" "}
                    <span className="font-mono text-foreground">
                      {record.manualVerification.targetBuildSha?.slice(0, 12) ?? "없음"}
                    </span>
                    {" · 산출물 "}
                    <span className="font-mono text-foreground">
                      {record.manualVerification.targetBuildArtifactSha256?.slice(0, 12) ?? "없음"}
                    </span>
                  </p>
                  <p>이 기록은 위 제출 빌드가 확인됐다는 뜻이 아닙니다.</p>
                </div>
              )}

              {record.verdict.reasons.length > 0 && (
                <ul className="list-inside list-disc space-y-0.5 text-2xs text-muted-foreground">
                  {record.verdict.reasons.map((reason) => (
                    <li key={`${record.evidenceId}-${reason}`} className="[overflow-wrap:anywhere]">
                      {reason}
                    </li>
                  ))}
                </ul>
              )}

              {record.artifacts.length > 0 && (
                <div className="space-y-1 border-t border-border/50 pt-2">
                  <div className="flex items-center gap-1 text-3xs font-medium text-muted-foreground">
                    <FileText className="size-3" />
                    산출물 ({record.artifacts.length})
                  </div>
                  <ul className="space-y-1">
                    {record.artifacts.map((artifact) => (
                      <li
                        key={artifact.artifactId}
                        className="flex flex-wrap items-center gap-2 text-2xs text-muted-foreground"
                      >
                        <span className="font-mono text-foreground [overflow-wrap:anywhere]">
                          {artifact.relativePath}
                        </span>
                        <span className="rounded bg-muted px-1.5 py-px text-3xs">
                          {ARTIFACT_KIND_NOTES[artifact.kind]}
                        </span>
                        {artifact.humanExportApproved ? (
                          <span className="text-3xs text-muted-foreground">
                            반출 허용으로 제출됨
                          </span>
                        ) : (
                          <span className="text-3xs text-muted-foreground">로컬 보관</span>
                        )}
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </article>
          ))}
        </div>
      )}
    </section>
  );
}

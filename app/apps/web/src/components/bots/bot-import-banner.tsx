import type { BringItOverSource } from "@codeden/contracts";
import { useState } from "react";
import { AF_BTN_SECONDARY, toneSurfaceStyle } from "./bot-design-tokens";
import { type BringItOverPreviewResponse, previewLocalImport } from "./bot-templates-api";

export interface BotImportBannerProps {
  readonly candidates: readonly BringItOverSource[];
  readonly onApplyImport: (preview: BringItOverPreviewResponse) => void;
}

export function BotImportBanner({ candidates, onApplyImport }: BotImportBannerProps) {
  const detectedCandidates = candidates.filter((c) => c.detected);
  const [busySourceId, setBusySourceId] = useState<string | null>(null);
  const [resultMsg, setResultMsg] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  if (detectedCandidates.length === 0) return null;

  const handleImportClick = async (candidate: BringItOverSource) => {
    setBusySourceId(candidate.sourceId);
    setErrorMsg(null);
    setResultMsg(null);
    try {
      const preview = await previewLocalImport(candidate.sourceId);
      if (!preview.ok) {
        setErrorMsg(preview.messageKo ?? "가져오기 미리보기에 실패했습니다.");
        return;
      }
      onApplyImport(preview);
      const count = preview.importedFiles?.length ?? 0;
      const skipped = preview.skippedPaths?.length ?? 0;
      setResultMsg(
        skipped > 0
          ? `문서 ${count}개 불러옴 · 비밀 파일 ${skipped}개 자동 제외됨`
          : `문서 ${count}개 안전하게 불러옴`,
      );
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "로컬 설정을 읽지 못했습니다.");
    } finally {
      setBusySourceId(null);
    }
  };

  return (
    <div
      data-testid="bring-it-over-banner"
      style={toneSurfaceStyle("needs")}
      className="flex flex-col gap-2 rounded-[var(--r-md)] px-3 py-2.5 text-xs"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-col gap-0.5">
          <span className="font-semibold text-foreground">
            이전 작업 환경의 봇 설정을 찾았습니다
          </span>
          <span className="text-[length:var(--t-2xs)] text-muted-foreground">
            API 키와 인증 파일은 제외하고 지침 문서만 안전 모드로 가져옵니다.
          </span>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          {detectedCandidates.map((candidate) => (
            <button
              key={candidate.sourceId}
              type="button"
              data-testid={`bring-it-over-btn-${candidate.sourceId}`}
              disabled={busySourceId !== null}
              onClick={() => {
                void handleImportClick(candidate);
              }}
              className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
            >
              {busySourceId === candidate.sourceId
                ? "불러오는 중..."
                : `${candidate.label} 가져오기`}
            </button>
          ))}
        </div>
      </div>
      {resultMsg ? (
        <p
          data-testid="bring-it-over-result"
          className="text-[length:var(--t-2xs)] font-medium text-foreground"
        >
          {resultMsg}
        </p>
      ) : null}
      {errorMsg ? (
        <p role="alert" className="text-[length:var(--t-2xs)] text-[var(--failed)]">
          {errorMsg}
        </p>
      ) : null}
    </div>
  );
}

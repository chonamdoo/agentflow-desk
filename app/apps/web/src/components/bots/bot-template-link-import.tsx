import { type FormEvent, useState } from "react";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import { type BotTemplateInstallSelection, fetchLinkTemplatePreview } from "./bot-templates-api";

export interface BotTemplateLinkImportProps {
  readonly open: boolean;
  readonly onPreviewReady: (selection: BotTemplateInstallSelection) => void;
  readonly onClose: () => void;
}

export function BotTemplateLinkImport({
  open,
  onPreviewReady,
  onClose,
}: BotTemplateLinkImportProps) {
  const [url, setUrl] = useState("");
  const [expectedSha256, setExpectedSha256] = useState("");
  const [busy, setBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  if (!open) return null;

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (!url.trim() || busy) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await fetchLinkTemplatePreview({
        url: url.trim(),
        ...(expectedSha256.trim() ? { expectedSha256: expectedSha256.trim().toLowerCase() } : {}),
      });
      if (!res.ok) {
        setErrorMsg(res.result.messageKo);
        return;
      }
      onPreviewReady(res.selection);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "링크 미리보기에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      onSubmit={handleSubmit}
      data-testid="from-a-link-panel"
      className="flex flex-col gap-2.5 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3 text-xs"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="font-semibold text-foreground">링크에서 봇 패키지 가져오기</span>
        <button
          type="button"
          onClick={onClose}
          className="text-[11px] text-muted-foreground hover:text-foreground"
        >
          닫기
        </button>
      </div>
      <p className="text-[11px] text-muted-foreground">
        HTTPS 주소와 선택적 무결성 해시를 확인한 뒤 안전 모드로 미리봅니다.
      </p>
      <input
        type="url"
        aria-label="링크 URL"
        value={url}
        onChange={(e) => setUrl(e.target.value)}
        placeholder="https://example.com/bot-pack.json"
        className={AF_INPUT_CLASS}
      />
      <input
        type="text"
        aria-label="선택적 무결성 해시"
        value={expectedSha256}
        onChange={(e) => setExpectedSha256(e.target.value)}
        placeholder="선택적 무결성 해시 (비워두어도 됩니다)"
        className={`${AF_INPUT_CLASS} font-mono text-[11px]`}
      />
      <details data-diagnostics-drawer="true" className="text-[11px] text-muted-foreground">
        <summary className="cursor-pointer hover:text-foreground">고급 무결성 안내</summary>
        <p className="mt-1">
          선택적 무결성 해시 입력 시 64자리 SHA-256 다이제스트로 다운로드 본문을 검증합니다.
        </p>
      </details>
      {errorMsg ? (
        <div
          role="alert"
          data-testid="from-a-link-error"
          style={toneSurfaceStyle("failed")}
          className="rounded-[9px] px-2.5 py-1.5 text-[11px] text-[var(--failed,var(--status-failed))]"
        >
          {errorMsg}
        </div>
      ) : null}
      <div className="flex justify-end gap-2">
        <button type="submit" disabled={busy || !url.trim()} className={AF_BTN_ACTION}>
          {busy ? "확인 중..." : "미리보기"}
        </button>
        <button type="button" onClick={onClose} className={AF_BTN_SECONDARY}>
          취소
        </button>
      </div>
    </form>
  );
}

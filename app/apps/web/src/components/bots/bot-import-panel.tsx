import type { BringItOverSource } from "@codeden/contracts";
import type { InstallIntentPreview } from "@codeden/contracts/bots";
import { type ChangeEvent, type FormEvent, useState } from "react";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  ToneBadge,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import {
  type BotTemplateInstallSelection,
  fetchBotCreateOptions,
  fetchLinkTemplatePreview,
  previewBundleImport,
  previewLocalImport,
} from "./bot-templates-api";
import { approveAndCommitPackInstall } from "./bots-api";

export interface BotImportPanelProps {
  readonly open: boolean;
  readonly initialCandidates?: readonly BringItOverSource[];
  readonly onCommitted?: (botId?: string) => void;
  readonly onPreviewReady?: (selection: BotTemplateInstallSelection) => void;
  readonly onClose: () => void;
}

type ImportSourceTab = "link" | "bundle" | "local";

function bufferToBase64(buf: ArrayBuffer): string {
  const bytes = new Uint8Array(buf);
  let binary = "";
  for (let i = 0; i < bytes.byteLength; i += 1) {
    binary += String.fromCharCode(bytes[i] ?? 0);
  }
  return btoa(binary);
}

export function BotImportPanel({
  open,
  initialCandidates,
  onCommitted,
  onPreviewReady,
  onClose,
}: BotImportPanelProps) {
  const [sourceTab, setSourceTab] = useState<ImportSourceTab>("link");
  const [url, setUrl] = useState("");
  const [expectedSha256, setExpectedSha256] = useState("");
  const [fileName, setFileName] = useState("BOT.md");
  const [rawText, setRawText] = useState("");
  const [zipBase64, setZipBase64] = useState<string | null>(null);
  const [selectedAgentSlug, setSelectedAgentSlug] = useState<string | undefined>(undefined);
  const [candidates, setCandidates] = useState<readonly BringItOverSource[]>(
    initialCandidates ?? [],
  );
  const [candidatesLoaded, setCandidatesLoaded] = useState(Boolean(initialCandidates));
  const [busy, setBusy] = useState(false);
  const [committing, setCommitting] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [selection, setSelection] = useState<BotTemplateInstallSelection | null>(null);
  const [blockedPreview, setBlockedPreview] = useState<InstallIntentPreview | null>(null);
  const [blockers, setBlockers] = useState<readonly string[]>([]);

  if (!open) return null;

  const activeInstallPreview = blockedPreview ?? selection?.installPreview ?? null;
  const activeBlockers =
    blockers.length > 0
      ? blockers
      : (activeInstallPreview?.findings
          .filter((f) => f.severity === "blocker")
          .map((f) => `${f.code}: ${f.locator}`) ?? []);
  const hasBlockers =
    activeBlockers.length > 0 ||
    Boolean(activeInstallPreview?.hasBlockers) ||
    Boolean(blockedPreview);
  const secretRemovedCount =
    activeInstallPreview?.findings.filter((f) => f.code === "secret_shape_removed").length ?? 0;
  const splitAgents = activeInstallPreview?.lossReport.splitAgentPreviews ?? [];
  const mcpMappings = activeInstallPreview?.mcpSlotMappings ?? [];
  const untrustedInstructions =
    activeInstallPreview?.pack?.instructionsMd?.trim() ||
    activeInstallPreview?.pack?.summary?.trim() ||
    "";

  const ensureLocalCandidates = async () => {
    if (candidatesLoaded) return;
    try {
      const opts = await fetchBotCreateOptions();
      setCandidates(opts.importCandidates);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "로컬 봇 후보를 확인하지 못했습니다.");
    } finally {
      setCandidatesLoaded(true);
    }
  };

  const applyOutcome = (outcome: Awaited<ReturnType<typeof fetchLinkTemplatePreview>>) => {
    if (!outcome.ok) {
      setSelection(null);
      setBlockedPreview(outcome.installPreview ?? null);
      setBlockers(outcome.result.blockers ?? []);
      setErrorMsg(outcome.result.messageKo);
      return;
    }
    setBlockedPreview(null);
    setBlockers([]);
    setErrorMsg(null);
    setSelection(outcome.selection);
  };

  const runPreview = async (agentOverride?: string) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      if (sourceTab === "link") {
        if (!url.trim()) return;
        const outcome = await fetchLinkTemplatePreview({
          url: url.trim(),
          ...(expectedSha256.trim() ? { expectedSha256: expectedSha256.trim().toLowerCase() } : {}),
          ...(agentOverride ? { selectedAgentSlug: agentOverride } : {}),
        });
        applyOutcome(outcome);
      } else if (sourceTab === "bundle") {
        const outcome = await previewBundleImport({
          fileName: fileName.trim() || "BOT.md",
          ...(zipBase64 ? { zipBase64 } : { rawText }),
          ...(agentOverride ? { selectedAgentSlug: agentOverride } : {}),
        });
        applyOutcome(outcome);
      }
    } catch (err) {
      setSelection(null);
      setErrorMsg(err instanceof Error ? err.message : "가져오기 미리보기에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const handleFormSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    await runPreview(selectedAgentSlug);
  };

  const handleFileUpload = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    setFileName(file.name);
    setErrorMsg(null);
    setBlockedPreview(null);
    setBlockers([]);
    if (file.name.toLowerCase().endsWith(".zip")) {
      const buf = await file.arrayBuffer();
      setZipBase64(bufferToBase64(buf));
      setRawText("");
    } else {
      const text = await file.text();
      setZipBase64(null);
      setRawText(text);
    }
  };

  const handleLocalPreview = async (sourceId: BringItOverSource["sourceId"]) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await previewLocalImport(sourceId);
      if (!res.ok) {
        setErrorMsg(res.messageKo ?? "로컬 환경 가져오기에 실패했습니다.");
        return;
      }
      if (res.intentId && res.previewSha256 && res.bundleSha256) {
        setBlockedPreview(null);
        setBlockers([]);
        setSelection({
          fallbackName: res.suggestedName ?? "가져온 로컬 봇",
          files: res.files ?? [],
          installPreview: res.installPreview,
          preview: {
            intentId: res.intentId,
            packName: res.suggestedName ?? "가져온 로컬 봇",
            sourceFormat: res.installPreview?.format ?? "bot_markdown_v1",
            bundleSha256: res.bundleSha256,
            previewSha256: res.previewSha256,
            targetAutonomyLevel: 0,
            routinesPaused: true,
            scriptsInert: true,
            enabledCapabilities: [],
            skillsCount: 0,
            blockers: [],
            lossReport: {
              droppedFields: [],
              droppedMultiAgentTopology: false,
              warnings: [],
            },
          },
        });
      }
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "로컬 가져오기에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const handleApproveCommit = async () => {
    if (!selection || hasBlockers || committing) return;
    if (selection.files.length === 0 && onPreviewReady) {
      onPreviewReady(selection);
      return;
    }
    setCommitting(true);
    setErrorMsg(null);
    try {
      const committed = await approveAndCommitPackInstall({
        intentId: selection.preview.intentId,
        previewSha256: selection.preview.previewSha256,
        files: selection.files,
        ...(typeof selection.policyEpoch === "number"
          ? { policyEpoch: selection.policyEpoch }
          : {}),
      });
      if (!committed.ok) {
        setErrorMsg(committed.error);
        return;
      }
      setSelection(null);
      onCommitted?.(committed.botId);
      onClose();
    } finally {
      setCommitting(false);
    }
  };

  return (
    <section
      data-testid="bot-import-panel"
      className="flex flex-col gap-3 rounded-[14px] border border-[var(--line-2,var(--border))] bg-[var(--s2,var(--secondary))] p-4 text-xs shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-col gap-0.5">
          <h3 className="text-[13.5px] font-semibold text-foreground">봇 가져오기</h3>
          <p className="text-[11px] text-muted-foreground">
            외부 링크, YAML·마크다운·ZIP 번들, 로컬 환경에서 봇을 안전 모드로 검토한 뒤 추가합니다.
          </p>
        </div>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            data-testid="import-source-link-tab"
            onClick={() => setSourceTab("link")}
            className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px] ${sourceTab === "link" ? "border-[var(--accent)] text-foreground" : ""}`}
          >
            링크·GitHub
          </button>
          <button
            type="button"
            data-testid="import-source-bundle-tab"
            onClick={() => setSourceTab("bundle")}
            className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px] ${sourceTab === "bundle" ? "border-[var(--accent)] text-foreground" : ""}`}
          >
            파일·붙여넣기
          </button>
          <button
            type="button"
            data-testid="import-source-local-tab"
            onClick={() => {
              setSourceTab("local");
              void ensureLocalCandidates();
            }}
            className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px] ${sourceTab === "local" ? "border-[var(--accent)] text-foreground" : ""}`}
          >
            로컬 환경
          </button>
          <button
            type="button"
            onClick={onClose}
            className="ml-1 text-[11px] text-muted-foreground hover:text-foreground"
          >
            닫기
          </button>
        </div>
      </div>

      {sourceTab === "link" ? (
        <form
          onSubmit={handleFormSubmit}
          data-testid="from-a-link-panel"
          className="flex flex-col gap-2"
        >
          <input
            type="url"
            aria-label="링크 URL"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder="https://github.com/owner/repo/blob/<40자리 커밋 해시>/BOT.md"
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
          <div className="flex justify-end gap-2">
            <button type="submit" disabled={busy || !url.trim()} className={AF_BTN_ACTION}>
              {busy ? "검사 중..." : "안전 미리보기"}
            </button>
          </div>
        </form>
      ) : null}

      {sourceTab === "bundle" ? (
        <form
          onSubmit={handleFormSubmit}
          data-testid="bundle-import-form"
          className="flex flex-col gap-2"
        >
          <div className="flex flex-wrap items-center gap-2">
            <input
              type="file"
              aria-label="봇 번들 파일 선택"
              accept=".json,.yaml,.yml,.md,.zip"
              onChange={(e) => {
                void handleFileUpload(e);
              }}
              className="text-[11px] text-muted-foreground file:mr-2 file:rounded-[8px] file:border file:border-[var(--line,var(--border))] file:bg-[var(--s1,var(--card))] file:px-2.5 file:py-1 file:text-[11px] file:text-foreground"
            />
            <input
              type="text"
              aria-label="파일 이름"
              value={fileName}
              onChange={(e) => setFileName(e.target.value)}
              placeholder="BOT.md / agents.yaml / pack.json"
              className={`${AF_INPUT_CLASS} max-w-[220px] font-mono text-[11px]`}
            />
          </div>
          <textarea
            aria-label="봇 설정 붙여넣기"
            rows={4}
            value={rawText}
            onChange={(e) => {
              setZipBase64(null);
              setRawText(e.target.value);
            }}
            placeholder="JSON, YAML 또는 BOT.md 본문을 붙여 넣으세요..."
            className={`${AF_INPUT_CLASS} min-h-[92px] font-mono text-[11px]`}
          />
          {zipBase64 ? (
            <p className="text-[11px] text-muted-foreground">
              ZIP 아카이브가 준비되었습니다 ({fileName}).
            </p>
          ) : null}
          <div className="flex justify-end gap-2">
            <button
              type="submit"
              disabled={busy || (!rawText.trim() && !zipBase64)}
              className={AF_BTN_ACTION}
            >
              {busy ? "검사 중..." : "안전 미리보기"}
            </button>
          </div>
        </form>
      ) : null}

      {sourceTab === "local" ? (
        <div data-testid="local-import-sources" className="flex flex-wrap gap-2">
          {candidates.filter((c) => c.detected).length === 0 ? (
            <p className="text-[11px] text-muted-foreground">감지된 로컬 봇 디렉터리가 없습니다.</p>
          ) : (
            candidates
              .filter((c) => c.detected)
              .map((candidate) => (
                <button
                  key={candidate.sourceId}
                  type="button"
                  disabled={busy}
                  onClick={() => {
                    void handleLocalPreview(candidate.sourceId);
                  }}
                  className={AF_BTN_SECONDARY}
                >
                  {candidate.label} 안전 미리보기
                </button>
              ))
          )}
        </div>
      ) : null}

      {splitAgents.length > 0 ? (
        <div
          data-testid="openbot-split-agent-picker"
          className="flex flex-col gap-1.5 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3"
        >
          <span className="text-[11px] font-semibold text-foreground">
            여러 봇이 포함된 번들입니다 — 가져올 봇을 하나씩 선택해 검토하세요
          </span>
          <div className="flex flex-wrap gap-1.5">
            {splitAgents.map((agent) => {
              const active =
                (selectedAgentSlug ?? activeInstallPreview?.pack?.packId) === agent.agentSlug;
              return (
                <button
                  key={agent.agentSlug}
                  type="button"
                  data-testid={`split-agent-${agent.agentSlug}`}
                  onClick={() => {
                    setSelectedAgentSlug(agent.agentSlug);
                    void runPreview(agent.agentSlug);
                  }}
                  className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px] ${active ? "border-[var(--accent)] text-foreground" : ""}`}
                >
                  {agent.title}
                </button>
              );
            })}
          </div>
        </div>
      ) : null}

      {errorMsg ? (
        <div
          role="alert"
          data-testid="from-a-link-error"
          style={toneSurfaceStyle("failed")}
          className="rounded-[9px] px-2.5 py-2 text-[11px] text-[var(--failed,var(--status-failed))]"
        >
          {errorMsg}
        </div>
      ) : null}

      {hasBlockers && activeBlockers.length > 0 ? (
        <ul
          role="alert"
          data-testid="import-blocker-alerts"
          style={toneSurfaceStyle("failed")}
          className="flex flex-col gap-1 rounded-[12px] px-3 py-2 font-mono text-[11px]"
        >
          {activeBlockers.map((b) => (
            <li key={b} className="text-[var(--failed,var(--status-failed))]">
              {b}
            </li>
          ))}
        </ul>
      ) : null}

      {selection || blockedPreview ? (
        <div className="flex flex-col gap-2.5">
          <div
            data-testid="import-authority-summary"
            className="flex flex-col gap-2 rounded-[12px] border border-foreground/20 bg-[var(--s2,var(--secondary))] p-3 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-semibold text-foreground">
                안전 요약 · {selection?.preview.packName ?? "검토 차단됨"}
              </span>
              <div className="flex flex-wrap gap-1.5">
                <ToneBadge tone="done" glyph="shield">
                  권한 0개 활성
                </ToneBadge>
                <ToneBadge tone="idle" glyph="shield">
                  매번 확인
                </ToneBadge>
                <ToneBadge tone="idle" glyph="paused">
                  예약 작업 멈춤
                </ToneBadge>
                <ToneBadge tone="idle" glyph="idle">
                  스크립트 비활성
                </ToneBadge>
              </div>
            </div>
            <div className="flex flex-wrap gap-3 text-[11px] text-muted-foreground">
              <span>제거된 비밀 항목: {secretRemovedCount}건</span>
              <span>
                보안 스캔: {hasBlockers ? "차단 항목 발견 (승인 불가)" : "위험 지시 없음"}
              </span>
            </div>
            {mcpMappings.length > 0 ? (
              <div className="flex flex-wrap items-center gap-1.5 pt-1 text-[11px]">
                <span className="text-muted-foreground">필요한 도구 연결:</span>
                {mcpMappings.map((m) => (
                  <ToneBadge key={m.slot} tone="needs" glyph="branch">
                    {m.displayName} ({m.marketplaceId})
                  </ToneBadge>
                ))}
                <a
                  href="/settings#mcp"
                  className="ml-1 text-[11px] font-medium text-foreground underline underline-offset-2"
                >
                  설정 / 도구 마켓플레이스에서 연결
                </a>
              </div>
            ) : null}
          </div>

          {untrustedInstructions ? (
            <div
              data-testid="import-untrusted-prose"
              className="flex flex-col gap-1 rounded-[12px] border border-dashed border-foreground/22 bg-foreground/[0.04] p-3"
            >
              <span className="text-[10.5px] font-semibold text-muted-foreground">
                가져온 지침 미리보기 (외부 텍스트 — 승인 전 실행되지 않음)
              </span>
              <pre className="max-h-[140px] overflow-y-auto whitespace-pre-wrap font-mono text-[11px] leading-[1.5] text-foreground">
                {untrustedInstructions}
              </pre>
            </div>
          ) : null}

          <div className="flex items-center justify-end gap-2 pt-1">
            <button type="button" onClick={onClose} className={AF_BTN_SECONDARY}>
              거절
            </button>
            <button
              type="button"
              data-testid="import-approve-btn"
              disabled={hasBlockers || !selection || committing}
              onClick={() => {
                void handleApproveCommit();
              }}
              className={AF_BTN_ACTION}
            >
              {committing ? "추가 중..." : "승인"}
            </button>
          </div>
        </div>
      ) : null}
    </section>
  );
}

import { BotCreateOptionsSchema, type BringItOverSource } from "@codeden/contracts";
import type { InstallIntentPreview } from "@codeden/contracts/bots";
import { type ChangeEvent, type FormEvent, useRef, useState } from "react";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  BotFilterButton,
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

type LocalCandidatesState =
  | { readonly status: "idle" | "loading" | "error" }
  | { readonly status: "ready"; readonly candidates: readonly BringItOverSource[] };

const LocalImportOptionsSchema = BotCreateOptionsSchema.pick({ importCandidates: true }).strip();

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
  const [localCandidates, setLocalCandidates] = useState<LocalCandidatesState>(() =>
    initialCandidates
      ? { status: "ready", candidates: initialCandidates.filter((c) => c.detected) }
      : { status: "idle" },
  );
  const localRequestInFlight = useRef(false);
  const latestPreviewRequest = useRef(0);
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

  const detectedCandidates = localCandidates.status === "ready" ? localCandidates.candidates : [];

  const ensureLocalCandidates = async () => {
    if (localRequestInFlight.current || localCandidates.status === "ready") return;
    localRequestInFlight.current = true;
    setLocalCandidates({ status: "loading" });
    try {
      const parsed = LocalImportOptionsSchema.safeParse(await fetchBotCreateOptions());
      setLocalCandidates(
        parsed.success
          ? { status: "ready", candidates: parsed.data.importCandidates.filter((c) => c.detected) }
          : { status: "error" },
      );
    } catch {
      setLocalCandidates({ status: "error" });
    } finally {
      localRequestInFlight.current = false;
    }
  };

  const selectSourceTab = (nextTab: ImportSourceTab) => {
    if (committing) return;
    if (nextTab !== sourceTab) {
      latestPreviewRequest.current += 1;
      setSourceTab(nextTab);
      setBusy(false);
      setErrorMsg(null);
      setSelection(null);
      setBlockedPreview(null);
      setBlockers([]);
      setSelectedAgentSlug(undefined);
    }
    if (nextTab === "local") void ensureLocalCandidates();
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
    latestPreviewRequest.current += 1;
    const requestId = latestPreviewRequest.current;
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
        if (requestId !== latestPreviewRequest.current) return;
        applyOutcome(outcome);
      } else if (sourceTab === "bundle") {
        const outcome = await previewBundleImport({
          fileName: fileName.trim() || "BOT.md",
          ...(zipBase64 ? { zipBase64 } : { rawText }),
          ...(agentOverride ? { selectedAgentSlug: agentOverride } : {}),
        });
        if (requestId !== latestPreviewRequest.current) return;
        applyOutcome(outcome);
      }
    } catch (err) {
      if (requestId !== latestPreviewRequest.current) return;
      setSelection(null);
      setErrorMsg(err instanceof Error ? err.message : "가져오기 미리보기에 실패했습니다.");
    } finally {
      if (requestId === latestPreviewRequest.current) setBusy(false);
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
    latestPreviewRequest.current += 1;
    const requestId = latestPreviewRequest.current;
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await previewLocalImport(sourceId);
      if (requestId !== latestPreviewRequest.current) return;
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
      } else {
        setErrorMsg("로컬 가져오기에 실패했습니다.");
      }
    } catch {
      if (requestId !== latestPreviewRequest.current) return;
      setErrorMsg("로컬 가져오기에 실패했습니다.");
    } finally {
      if (requestId === latestPreviewRequest.current) setBusy(false);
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
      className="flex flex-col gap-[var(--s3u)] rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--s2)] p-[var(--s4u)] text-xs shadow-[inset_0_1px_0_var(--hl)]"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-col gap-0.5">
          <h3 className="text-[length:var(--t-ui)] font-semibold text-foreground">봇 가져오기</h3>
          <p className="text-[length:var(--t-2xs)] text-muted-foreground">
            외부 링크, YAML·마크다운·ZIP 번들, 로컬 환경에서 봇을 안전 모드로 검토한 뒤 추가합니다.
          </p>
        </div>
        <div className="flex items-center gap-1.5">
          <BotFilterButton
            active={sourceTab === "link"}
            data-testid="import-source-link-tab"
            onClick={() => selectSourceTab("link")}
            className="text-[length:var(--t-2xs)]"
          >
            링크·GitHub
          </BotFilterButton>
          <BotFilterButton
            active={sourceTab === "bundle"}
            data-testid="import-source-bundle-tab"
            onClick={() => selectSourceTab("bundle")}
            className="text-[length:var(--t-2xs)]"
          >
            파일·붙여넣기
          </BotFilterButton>
          <BotFilterButton
            active={sourceTab === "local"}
            data-testid="import-source-local-tab"
            onClick={() => selectSourceTab("local")}
            className="text-[length:var(--t-2xs)]"
          >
            로컬 환경
          </BotFilterButton>
          <button
            type="button"
            onClick={onClose}
            className="ml-1 text-[length:var(--t-2xs)] text-muted-foreground hover:text-foreground"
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
            className={`${AF_INPUT_CLASS} font-mono text-[length:var(--t-2xs)]`}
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
              className="text-[length:var(--t-2xs)] text-muted-foreground file:mr-2 file:rounded-[var(--r-md)] file:border file:border-[var(--line,var(--border))] file:bg-[var(--s1,var(--card))] file:px-2.5 file:py-1 file:text-[length:var(--t-2xs)] file:text-foreground"
            />
            <input
              type="text"
              aria-label="파일 이름"
              value={fileName}
              onChange={(e) => setFileName(e.target.value)}
              placeholder="BOT.md / agents.yaml / pack.json"
              className={`${AF_INPUT_CLASS} max-w-55 font-mono text-[length:var(--t-2xs)]`}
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
            className={`${AF_INPUT_CLASS} min-h-23 font-mono text-[length:var(--t-2xs)]`}
          />
          {zipBase64 ? (
            <p className="text-[length:var(--t-2xs)] text-muted-foreground">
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
          {localCandidates.status === "loading" ? (
            <p className="text-[length:var(--t-2xs)] text-muted-foreground">
              로컬 봇을 확인하는 중입니다...
            </p>
          ) : null}
          {localCandidates.status === "error" ? (
            <div
              role="alert"
              style={toneSurfaceStyle()}
              className="rounded-[var(--r-md)] px-[var(--s2_5u)] py-[var(--s2u)] text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
            >
              로컬 봇 후보를 확인하지 못했습니다. 로컬 환경 탭을 다시 눌러 주세요.
            </div>
          ) : null}
          {localCandidates.status === "ready" && detectedCandidates.length === 0 ? (
            <p className="text-[length:var(--t-2xs)] text-muted-foreground">
              감지된 로컬 봇 디렉터리가 없습니다.
            </p>
          ) : null}
          {detectedCandidates.map((candidate) => (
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
          ))}
        </div>
      ) : null}

      {splitAgents.length > 0 ? (
        <div
          data-testid="openbot-split-agent-picker"
          className="flex flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3"
        >
          <span className="text-[length:var(--t-2xs)] font-semibold text-foreground">
            여러 봇이 포함된 번들입니다 — 가져올 봇을 하나씩 선택해 검토하세요
          </span>
          <div className="flex flex-wrap gap-1.5">
            {splitAgents.map((agent) => {
              const active =
                (selectedAgentSlug ?? activeInstallPreview?.pack?.packId) === agent.agentSlug;
              return (
                <BotFilterButton
                  key={agent.agentSlug}
                  active={active}
                  data-testid={`split-agent-${agent.agentSlug}`}
                  onClick={() => {
                    setSelectedAgentSlug(agent.agentSlug);
                    void runPreview(agent.agentSlug);
                  }}
                  className="text-[length:var(--t-2xs)]"
                >
                  {agent.title}
                </BotFilterButton>
              );
            })}
          </div>
        </div>
      ) : null}

      {errorMsg ? (
        <div
          role="alert"
          data-testid="from-a-link-error"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-2.5 py-2 text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
        >
          {errorMsg}
        </div>
      ) : null}

      {hasBlockers && activeBlockers.length > 0 ? (
        <ul
          role="alert"
          data-testid="import-blocker-alerts"
          style={toneSurfaceStyle()}
          className="flex flex-col gap-1 rounded-[var(--r-md)] px-3 py-2 font-mono text-[length:var(--t-2xs)]"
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
            className="flex flex-col gap-[var(--s2u)] rounded-[var(--r-lg)] border border-foreground/20 bg-[var(--s2)] p-[var(--s3u)] shadow-[inset_0_1px_0_var(--hl)]"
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
            <div className="flex flex-wrap gap-3 text-[length:var(--t-2xs)] text-muted-foreground">
              <span>제거된 비밀 항목: {secretRemovedCount}건</span>
              <span>
                보안 스캔: {hasBlockers ? "차단 항목 발견 (승인 불가)" : "위험 지시 없음"}
              </span>
            </div>
            {mcpMappings.length > 0 ? (
              <div className="flex flex-wrap items-center gap-1.5 pt-1 text-[length:var(--t-2xs)]">
                <span className="text-muted-foreground">필요한 도구 연결:</span>
                {mcpMappings.map((m) => (
                  <ToneBadge key={m.slot} tone="needs" glyph="branch">
                    {m.displayName} ({m.marketplaceId})
                  </ToneBadge>
                ))}
                <a
                  href="/settings#mcp"
                  className="ml-1 text-[length:var(--t-2xs)] font-medium text-foreground underline underline-offset-2"
                >
                  설정 / 도구 마켓플레이스에서 연결
                </a>
              </div>
            ) : null}
          </div>

          {untrustedInstructions ? (
            <div
              data-testid="import-untrusted-prose"
              className="flex flex-col gap-1 rounded-[var(--r-md)] border border-dashed border-foreground/22 bg-foreground/[0.04] p-3"
            >
              <span className="text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
                가져온 지침 미리보기 (외부 텍스트 — 승인 전 실행되지 않음)
              </span>
              <pre className="max-h-35 overflow-y-auto whitespace-pre-wrap font-mono text-[length:var(--t-2xs)] leading-[1.5] text-foreground">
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

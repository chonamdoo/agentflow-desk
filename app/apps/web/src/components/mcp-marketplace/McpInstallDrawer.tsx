import type {
  McpCatalogEntry,
  McpMarketplaceInstallView,
  McpMarketplacePreviewResponse,
  McpMarketplaceProviderTarget,
  McpServerTestResult,
} from "@codeden/contracts";
import { AlertTriangle, CheckCircle2, Lock, PlugZap, ShieldCheck, X } from "lucide-react";
import { useId, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useClient } from "@/lib/api";
import { useProviderChoices } from "@/lib/provider-choices";
import { evaluateMcpInstallState } from "./mcp-install-state";

export interface BotOptionItem {
  readonly botId: string;
  readonly name: string;
}

export interface McpInstallDrawerProps {
  readonly entry: McpCatalogEntry | null;
  readonly existingInstall?: McpMarketplaceInstallView | null;
  readonly projectId?: string | null;
  readonly bots?: readonly BotOptionItem[];
  readonly initialBotScopeMode?: "all" | "selected";
  readonly onClose: () => void;
  readonly onInstalled: (install: McpMarketplaceInstallView) => void;
}

function buildDefaultConfigValues(entry: McpCatalogEntry | null): Record<string, string> {
  if (!entry) return {};
  const defaults: Record<string, string> = {};
  for (const field of entry.configFields) {
    if (typeof field.defaultValue === "string") {
      defaults[field.key] = field.defaultValue;
    }
  }
  return defaults;
}

function isIntentConflictError(err: unknown): boolean {
  if (typeof err === "object" && err !== null && "status" in err) {
    if ((err as { status?: unknown }).status === 409) {
      return true;
    }
  }
  const msg = err instanceof Error ? err.message : String(err);
  return (
    /\b409\b/.test(msg) ||
    msg.includes("intent_mismatch_or_expired") ||
    msg.includes("Install intent not found or expired") ||
    msg.includes("Install intent hash mismatch")
  );
}

export function McpInstallDrawer({
  entry,
  existingInstall = null,
  projectId = null,
  bots = [],
  initialBotScopeMode,
  onClose,
  onInstalled,
}: McpInstallDrawerProps) {
  const client = useClient();
  const providerChoices = useProviderChoices({});
  const titleId = useId();
  const resolvedInitialScopeMode: "all" | "selected" =
    initialBotScopeMode ?? ((existingInstall?.targetBotIds.length ?? 0) > 0 ? "selected" : "all");
  const drawerSessionKey = entry
    ? `${entry.id}:${existingInstall?.installId ?? "new"}:${existingInstall?.updatedAt ?? 0}:${resolvedInitialScopeMode}`
    : "closed";
  const [syncedSessionKey, setSyncedSessionKey] = useState(drawerSessionKey);
  const [step, setStep] = useState<"configure" | "confirm">("configure");
  const [configValues, setConfigValues] = useState<Record<string, string>>(() =>
    buildDefaultConfigValues(entry),
  );
  const [secrets, setSecrets] = useState<Record<string, string>>({});
  const [pickedProviders, setPickedProviders] = useState<McpMarketplaceProviderTarget[] | null>(
    () => existingInstall?.targetProviders ?? null,
  );
  const targetProviders = useMemo(
    () => pickedProviders ?? [providerChoices.first],
    [pickedProviders, providerChoices.first],
  );
  const [targetBotIds, setTargetBotIds] = useState<string[]>(
    () => existingInstall?.targetBotIds ?? [],
  );
  const [botScopeMode, setBotScopeMode] = useState<"all" | "selected">(resolvedInitialScopeMode);
  const [preview, setPreview] = useState<McpMarketplacePreviewResponse | null>(null);
  const [testResult, setTestResult] = useState<McpServerTestResult | null>(null);
  const [previewTestErrored, setPreviewTestErrored] = useState(false);
  const [confirmedByOwner, setConfirmedByOwner] = useState(false);
  const [busyPreview, setBusyPreview] = useState(false);
  const [busyTest, setBusyTest] = useState(false);
  const [busyInstall, setBusyInstall] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const sessionGenRef = useRef(0);

  if (syncedSessionKey !== drawerSessionKey) {
    sessionGenRef.current += 1;
    setSyncedSessionKey(drawerSessionKey);
    setConfigValues(buildDefaultConfigValues(entry));
    setSecrets({});
    setPickedProviders(existingInstall?.targetProviders ?? null);
    setTargetBotIds(existingInstall?.targetBotIds ?? []);
    setBotScopeMode(resolvedInitialScopeMode);
    setPreview(null);
    setTestResult(null);
    setPreviewTestErrored(false);
    setConfirmedByOwner(false);
    setBusyPreview(false);
    setBusyTest(false);
    setBusyInstall(false);
    setStep("configure");
    setError(null);
  }

  const missingRequired = useMemo(() => {
    if (!entry) return null;
    if (targetProviders.length === 0) {
      return "연결할 코딩 에이전트를 1개 이상 선택해 주세요.";
    }
    if (botScopeMode === "selected" && targetBotIds.length === 0) {
      return "사용할 봇을 1개 이상 선택하거나 '모든 허용된 봇'을 선택해 주세요.";
    }
    for (const field of entry.configFields) {
      if (field.required && !(configValues[field.key] ?? "").trim()) {
        return `필수 설정을 입력해 주세요: ${field.labelKo}`;
      }
    }
    for (const sec of entry.requiredSecrets) {
      const hasSaved = Boolean(existingInstall?.vaultRefs[sec.envOrHeader]);
      if (sec.required && !hasSaved && !(secrets[sec.envOrHeader] ?? "").trim()) {
        return `필수 자격 증명을 입력해 주세요: ${sec.labelKo}`;
      }
    }
    return null;
  }, [entry, configValues, secrets, existingInstall, targetProviders, botScopeMode, targetBotIds]);

  if (!entry) {
    return null;
  }

  const targetInstallId = existingInstall?.installId ?? entry.id;
  const existingEval = existingInstall ? evaluateMcpInstallState(existingInstall) : null;

  const invalidateApprovalState = () => {
    sessionGenRef.current += 1;
    setPreview(null);
    setTestResult(null);
    setPreviewTestErrored(false);
    setConfirmedByOwner(false);
    setBusyPreview(false);
    setBusyTest(false);
    setBusyInstall(false);
  };

  const trimmedConfig = Object.fromEntries(
    Object.entries(configValues)
      .map(([k, v]) => [k, v.trim()] as const)
      .filter(([, v]) => v.length > 0),
  );
  const trimmedSecrets = Object.fromEntries(
    Object.entries(secrets)
      .map(([k, v]) => [k, v.trim()] as const)
      .filter(([, v]) => v.length > 0),
  );

  async function handlePreview() {
    if (!entry || busyPreview) return;
    if (missingRequired) {
      setError(missingRequired);
      return;
    }
    const gen = sessionGenRef.current;
    setPickedProviders(targetProviders);
    setBusyPreview(true);
    setError(null);
    try {
      const effectiveTargetBotIds = botScopeMode === "all" ? [] : targetBotIds;
      if (botScopeMode === "selected" && effectiveTargetBotIds.length === 0) {
        setError("사용할 봇을 1개 이상 선택하거나 '모든 허용된 봇'을 선택해 주세요.");
        return;
      }
      const res = await client.mcpMarketplace.preview({
        catalogId: entry.id,
        installId: existingInstall?.installId,
        configValues: trimmedConfig,
        targetProviders,
        targetBotIds: effectiveTargetBotIds,
      });
      if (gen !== sessionGenRef.current) return;
      setPreview(res);
      setTestResult(null);
      setPreviewTestErrored(false);
      setConfirmedByOwner(false);
      setStep("confirm");
    } catch (e) {
      if (gen !== sessionGenRef.current) return;
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      if (gen === sessionGenRef.current) {
        setBusyPreview(false);
      }
    }
  }

  async function handlePreviewTest() {
    if (!entry || busyTest || busyInstall) return;
    if (!confirmedByOwner) {
      setError("연결 테스트를 실행하기 전에 소유자 확인에 체크해 주세요.");
      return;
    }
    const gen = sessionGenRef.current;
    setBusyTest(true);
    setTestResult(null);
    setPreviewTestErrored(false);
    setError(null);
    try {
      const res = await client.mcpMarketplace.previewTest({
        catalogId: entry.id,
        configValues: trimmedConfig,
        secrets: trimmedSecrets,
        confirmedByOwner: true,
      });
      if (gen !== sessionGenRef.current) return;
      setTestResult(res);
      setPreviewTestErrored(!res.ok);
    } catch (e) {
      if (gen !== sessionGenRef.current) return;
      setTestResult(null);
      setPreviewTestErrored(true);
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      if (gen === sessionGenRef.current) {
        setBusyTest(false);
      }
    }
  }

  async function handleConfirmInstall() {
    if (busyTest || busyInstall) {
      return;
    }
    if (testResult?.ok === false || previewTestErrored) {
      setError(
        "연결 테스트에 실패하여 설치를 확정할 수 없습니다. 설정을 수정하거나 다시 테스트해 주세요.",
      );
      return;
    }
    if (!preview || !confirmedByOwner || missingRequired) {
      setError("실행 미리보기를 확인하고 소유자 승인에 체크해 주세요.");
      return;
    }
    const gen = sessionGenRef.current;
    setBusyInstall(true);
    setError(null);
    try {
      const effectiveTargetBotIds = botScopeMode === "all" ? [] : targetBotIds;
      if (botScopeMode === "selected" && effectiveTargetBotIds.length === 0) {
        setError("사용할 봇을 1개 이상 선택하거나 '모든 허용된 봇'을 선택해 주세요.");
        return;
      }
      const res = await client.mcpMarketplace.install({
        intentId: preview.intentId,
        expectedIntentHash: preview.intentHash,
        confirmedByOwner: true,
        secrets: trimmedSecrets,
        syncNativeFiles: false,
        targetProviders,
        targetBotIds: effectiveTargetBotIds,
        configValues: trimmedConfig,
      });
      if (gen !== sessionGenRef.current) return;
      setSecrets({});
      invalidateApprovalState();
      onInstalled(res.install);
      onClose();
    } catch (e) {
      if (gen !== sessionGenRef.current) return;
      if (isIntentConflictError(e)) {
        invalidateApprovalState();
        setStep("configure");
      }
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      if (gen === sessionGenRef.current) {
        setBusyInstall(false);
      }
    }
  }

  const commandPreview =
    preview?.resolvedSpecWithoutSecrets.type === "stdio"
      ? [
          preview.resolvedSpecWithoutSecrets.command,
          ...(preview.resolvedSpecWithoutSecrets.args ?? []),
        ].join(" ")
      : (preview?.resolvedSpecWithoutSecrets.url ?? "");

  const previewTestFailed = testResult?.ok === false || previewTestErrored;
  const canConfirmInstall = Boolean(
    preview &&
      confirmedByOwner &&
      !missingRequired &&
      !busyInstall &&
      !busyTest &&
      !previewTestFailed,
  );

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-end bg-black/55 backdrop-blur-xs"
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      data-testid="mcp-install-drawer"
    >
      <div className="card flex h-full w-full max-w-xl flex-col gap-4 overflow-y-auto rounded-none border-l border-line2 p-6 pb-10 scroll-pb-10 scroll-thin sm:rounded-l-2xl">
        <div className="flex items-start justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <h2 id={titleId} className="text-base font-bold text-fg">
                {entry.titleKo} 설치
              </h2>
              <span className="badge border-line2 bg-s2 text-fg2">
                <ShieldCheck className="size-3" />
                {entry.trustTier === "verified_official"
                  ? "공식 검증"
                  : entry.trustTier === "verified_partner"
                    ? "파트너 검증"
                    : "버전 고정"}
              </span>
            </div>
            <p className="mt-1 text-xs text-fg3">{entry.summaryKo}</p>
          </div>
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            aria-label="설치 창 닫기"
            onClick={() => {
              setSecrets({});
              invalidateApprovalState();
              onClose();
            }}
          >
            <X className="size-4" />
          </Button>
        </div>

        <div className="well flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-2xs text-fg2">
          <span>
            설치본 ID: <code data-testid="mcp-drawer-install-id">{targetInstallId}</code>
          </span>
          <span className="badge text-3xs" data-testid="mcp-drawer-scope">
            {projectId ? `사용자 전역 설치 · 현재 프로젝트 ${projectId}` : "사용자 전역 설치"}
          </span>
        </div>

        {existingInstall && existingEval ? (
          <div
            className="rounded-lg border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,transparent)] px-3 py-2 text-xs text-fg"
            data-testid="mcp-existing-install-notice"
          >
            이미 설치된 항목(<code>{existingInstall.installId}</code> ·{" "}
            {existingEval.usabilityLabel}
            )을 갱신합니다. 중복 설치본을 새로 만들지 않고 같은 설치본 ID로 덮어쓰며 새 소유자
            승인이 필요합니다.
          </div>
        ) : null}

        {step === "configure" ? (
          <div className="flex flex-col gap-4">
            {entry.configFields.map((field) => (
              <div key={field.key} className="flex flex-col gap-1.5">
                <Label htmlFor={`mcp-cfg-${field.key}`} className="text-xs text-fg2">
                  {field.labelKo}
                  {field.required ? " (필수)" : ""}
                </Label>
                <Input
                  id={`mcp-cfg-${field.key}`}
                  data-testid={`mcp-cfg-${field.key}`}
                  value={configValues[field.key] ?? ""}
                  placeholder={field.placeholder ?? ""}
                  onChange={(e) => {
                    invalidateApprovalState();
                    setConfigValues((prev) => ({ ...prev, [field.key]: e.target.value }));
                  }}
                />
              </div>
            ))}

            {entry.requiredSecrets.length > 0 ? (
              <div className="well flex flex-col gap-3 p-3.5">
                <div className="flex items-center gap-1.5 text-xs font-semibold text-fg2">
                  <Lock className="size-3.5" />
                  <span>자격 증명 (쓰기 전용 · Vault 0600 암호화 저장)</span>
                </div>
                {entry.requiredSecrets.map((sec) => {
                  const hasSaved = Boolean(existingInstall?.vaultRefs[sec.envOrHeader]);
                  return (
                    <div key={sec.envOrHeader} className="flex flex-col gap-1">
                      <Label htmlFor={`mcp-sec-${sec.envOrHeader}`} className="text-xs text-fg2">
                        {sec.labelKo} · <code>{sec.envOrHeader}</code>
                      </Label>
                      <Input
                        id={`mcp-sec-${sec.envOrHeader}`}
                        data-testid={`mcp-secret-${sec.envOrHeader}`}
                        type="password"
                        autoComplete="off"
                        value={secrets[sec.envOrHeader] ?? ""}
                        placeholder={
                          hasSaved
                            ? "저장된 시크릿 유지 (교체할 때만 입력)"
                            : `${sec.envOrHeader} 입력 (저장 후 다시 표시되지 않음)`
                        }
                        onChange={(e) => {
                          invalidateApprovalState();
                          setSecrets((prev) => ({ ...prev, [sec.envOrHeader]: e.target.value }));
                        }}
                      />
                    </div>
                  );
                })}
              </div>
            ) : null}

            <div className="flex flex-col gap-2">
              <span className="text-xs font-semibold text-fg2">연결할 코딩 에이전트</span>
              <div className="flex flex-wrap gap-2">
                {[...new Set([...providerChoices.ids, ...targetProviders])].map((id) => {
                  const active = targetProviders.includes(id);
                  return (
                    <button
                      key={id}
                      type="button"
                      data-testid={`mcp-provider-toggle-${id}`}
                      aria-pressed={active}
                      className={
                        active
                          ? "chip border-fg/30 bg-s3 font-semibold text-fg"
                          : "chip bg-s2 text-fg3"
                      }
                      onClick={() => {
                        invalidateApprovalState();
                        setPickedProviders(
                          active
                            ? targetProviders.filter((p) => p !== id)
                            : [...targetProviders, id],
                        );
                      }}
                    >
                      {providerChoices.label(id)}
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="flex flex-col gap-2" data-testid="mcp-bot-scope-section">
              <span className="text-xs font-semibold text-fg2">쓸 수 있는 봇</span>
              <div
                role="radiogroup"
                aria-label="쓸 수 있는 봇 범위"
                className="flex flex-col gap-1.5"
              >
                <button
                  type="button"
                  role="radio"
                  aria-checked={botScopeMode === "all"}
                  data-testid="mcp-bot-scope-all"
                  onClick={() => {
                    invalidateApprovalState();
                    setBotScopeMode("all");
                    setTargetBotIds([]);
                  }}
                  className={
                    botScopeMode === "all"
                      ? "flex items-start gap-2.5 rounded-[var(--r-md)] bg-s2 px-3 py-2 text-left text-fg"
                      : "flex items-start gap-2.5 rounded-[var(--r-md)] bg-s1 px-3 py-2 text-left text-fg3"
                  }
                >
                  <span
                    className={
                      botScopeMode === "all"
                        ? "mt-0.5 size-3.5 shrink-0 rounded-[var(--r-pill)] bg-[var(--action)]"
                        : "mt-0.5 size-3.5 shrink-0 rounded-[var(--r-pill)] border border-line2"
                    }
                  />
                  <span className="min-w-0">
                    <span className="block text-xs font-semibold text-fg">모든 허용된 봇</span>
                    <span className="block text-2xs text-fg3">
                      권한이 있는 봇이라면 바로 쓸 수 있어요
                    </span>
                  </span>
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={botScopeMode === "selected"}
                  data-testid="mcp-bot-scope-selected"
                  onClick={() => {
                    invalidateApprovalState();
                    setBotScopeMode("selected");
                  }}
                  className={
                    botScopeMode === "selected"
                      ? "flex items-start gap-2.5 rounded-[var(--r-md)] bg-s2 px-3 py-2 text-left text-fg"
                      : "flex items-start gap-2.5 rounded-[var(--r-md)] bg-s1 px-3 py-2 text-left text-fg3"
                  }
                >
                  <span
                    className={
                      botScopeMode === "selected"
                        ? "mt-0.5 size-3.5 shrink-0 rounded-[var(--r-pill)] bg-[var(--action)]"
                        : "mt-0.5 size-3.5 shrink-0 rounded-[var(--r-pill)] border border-line2"
                    }
                  />
                  <span className="min-w-0">
                    <span className="block text-xs font-semibold text-fg">선택한 봇만</span>
                    <span className="block text-2xs text-fg3">
                      지정한 봇에게만 이 도구를 열어요
                    </span>
                  </span>
                </button>
              </div>
              {botScopeMode === "selected" ? (
                <div className="flex flex-col gap-1.5 pt-1">
                  {bots.length > 0 ? (
                    <div className="flex flex-wrap gap-2">
                      {bots.map((bot) => {
                        const active = targetBotIds.includes(bot.botId);
                        return (
                          <button
                            key={bot.botId}
                            type="button"
                            className={
                              active
                                ? "chip border-fg/30 bg-s3 font-semibold text-fg"
                                : "chip bg-s2 text-fg3"
                            }
                            onClick={() => {
                              invalidateApprovalState();
                              setError(null);
                              setTargetBotIds((prev) =>
                                prev.includes(bot.botId)
                                  ? prev.filter((id) => id !== bot.botId)
                                  : [...prev, bot.botId],
                              );
                            }}
                          >
                            {bot.name}
                          </button>
                        );
                      })}
                    </div>
                  ) : (
                    <p className="text-2xs text-fg3">아직 만들었거나 고를 수 있는 봇이 없어요.</p>
                  )}
                  {targetBotIds.length === 0 ? (
                    <p className="text-2xs text-[var(--amb)]" data-testid="mcp-bot-scope-error">
                      봇을 1개 이상 선택하거나 ‘모든 허용된 봇’으로 바꿔야 저장할 수 있어요.
                    </p>
                  ) : null}
                </div>
              ) : null}
            </div>
          </div>
        ) : (
          <div className="flex flex-col gap-4">
            {preview ? (
              <div
                className="authority flex flex-col gap-2.5 p-4"
                data-testid="mcp-authority-preview"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-bold text-fg">실행 내용 및 권한 확인</span>
                  <span className="badge text-2xs">
                    {preview.riskTier === "read_only" ? "읽기 전용" : "외부 변경 포함 · 승인 필요"}
                  </span>
                </div>
                <pre className="well overflow-x-auto px-3 py-2 font-mono text-2xs text-fg">
                  {commandPreview}
                </pre>
                <div className="text-2xs text-fg2">
                  설치본 ID: <code data-testid="mcp-preview-install-id">{preview.installId}</code> ·
                  제공자: {preview.targetProviders.map(providerChoices.label).join(", ")} · 고정
                  버전: <code>{preview.pinnedVersion}</code> · 허용 작업:{" "}
                  {preview.defaultActionClasses.join(", ")}
                </div>
                {!preview.hostCompatible ? (
                  <div className="flex items-start gap-2 rounded-lg border border-[color-mix(in_oklch,var(--needs)_45%,transparent)] bg-[color-mix(in_oklch,var(--needs)_12%,transparent)] px-3 py-2 text-xs text-fg">
                    <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-[var(--needs)]" />
                    <span>
                      현재 호스트 환경과 서버 권장 호스트가 다릅니다. 연결 가능 여부를 확인한 뒤
                      승인하세요.
                    </span>
                  </div>
                ) : null}
              </div>
            ) : null}

            <div
              className="bot-prose flex flex-col gap-2 p-3.5"
              data-testid="mcp-untrusted-tools-box"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-semibold text-fg2">외부 서버가 보고한 도구 목록</span>
                <Button
                  type="button"
                  size="xs"
                  variant="outline"
                  disabled={busyTest || busyInstall}
                  data-testid="mcp-preview-test-btn"
                  onClick={() => void handlePreviewTest()}
                >
                  <PlugZap className="mr-1 size-3" />
                  {busyTest ? "테스트 중…" : "연결 테스트"}
                </Button>
              </div>
              <p className="text-2xs text-fg3">
                {entry.expectedToolsPreview.length > 0
                  ? entry.expectedToolsPreview.join(", ")
                  : "사전 등록된 도구 예시가 없습니다."}
              </p>
              {testResult ? (
                testResult.ok ? (
                  testResult.toolCount > 0 || testResult.morePages ? (
                    <div
                      className="flex items-center gap-1.5 text-2xs text-[var(--done)]"
                      data-testid="mcp-preview-test-result"
                    >
                      <CheckCircle2 className="size-3.5" />
                      <span>
                        연결 확인됨 ({testResult.toolCount}개 도구):{" "}
                        {testResult.tools
                          .slice(0, 6)
                          .map((t) => t.name)
                          .join(", ")}
                      </span>
                    </div>
                  ) : (
                    <div
                      className="text-2xs text-[var(--needs)]"
                      data-testid="mcp-preview-test-result"
                    >
                      연결되었지만 보고된 도구가 0개입니다. 연결만으로 사용 가능 처리되지 않습니다.
                    </div>
                  )
                ) : (
                  <div
                    className="text-2xs text-[var(--failed)]"
                    data-testid="mcp-preview-test-result"
                  >
                    연결 테스트 실패 ({testResult.stage}): {testResult.error}
                  </div>
                )
              ) : null}
            </div>

            {previewTestFailed ? (
              <div
                className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-2xs text-[var(--failed)]"
                data-testid="mcp-preview-test-blocked"
              >
                연결 테스트에 실패하여 설치를 확정할 수 없습니다. 이전 단계에서 설정을 수정하거나
                연결 테스트를 다시 통과하세요.
              </div>
            ) : null}

            <label className="well flex cursor-pointer items-center gap-2.5 p-3 text-xs font-semibold text-fg">
              <input
                type="checkbox"
                data-testid="mcp-owner-confirm-checkbox"
                checked={confirmedByOwner}
                onChange={(e) => {
                  setConfirmedByOwner(e.target.checked);
                  setError(null);
                }}
              />
              <span>위 실행 명령, 고정 버전, 권한 범위를 확인했으며 설치를 승인합니다.</span>
            </label>
          </div>
        )}

        {error ? (
          <div
            className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-xs text-[var(--failed)]"
            data-testid="mcp-install-error"
          >
            {error}
          </div>
        ) : null}

        <div className="mt-auto flex items-center justify-between gap-2 border-t border-line pt-4">
          {step === "configure" ? (
            <>
              <Button
                type="button"
                variant="ghost"
                data-testid="mcp-install-cancel-btn"
                onClick={() => {
                  setSecrets({});
                  invalidateApprovalState();
                  onClose();
                }}
              >
                취소
              </Button>
              <button
                type="button"
                className="btn action"
                disabled={busyPreview || (botScopeMode === "selected" && targetBotIds.length === 0)}
                data-testid="mcp-install-preview-btn"
                onClick={() => void handlePreview()}
              >
                {busyPreview ? "미리보기 생성 중…" : "1단계 · 실행 미리보기"}
              </button>
            </>
          ) : (
            <>
              <Button
                type="button"
                variant="ghost"
                data-testid="mcp-install-back-btn"
                onClick={() => {
                  setStep("configure");
                  invalidateApprovalState();
                }}
              >
                이전
              </Button>
              <button
                type="button"
                className="btn action"
                disabled={!canConfirmInstall}
                data-testid="mcp-install-confirm-btn"
                onClick={() => void handleConfirmInstall()}
              >
                {busyInstall ? "설치 중…" : "2단계 · 설치 확정"}
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

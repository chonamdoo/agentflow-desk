import type {
  McpCatalogEntry,
  McpMarketplaceInstallView,
  McpMarketplacePreviewResponse,
  McpMarketplaceProviderTarget,
  McpServerTestResult,
} from "@codeden/contracts";
import { AlertTriangle, CheckCircle2, Lock, PlugZap, ShieldCheck, X } from "lucide-react";
import { useEffect, useId, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useClient } from "@/lib/api";

export interface BotOptionItem {
  readonly botId: string;
  readonly name: string;
}

export interface McpInstallDrawerProps {
  readonly entry: McpCatalogEntry | null;
  readonly existingInstall?: McpMarketplaceInstallView | null;
  readonly bots?: readonly BotOptionItem[];
  readonly onClose: () => void;
  readonly onInstalled: (install: McpMarketplaceInstallView) => void;
}

const PROVIDERS: readonly { id: McpMarketplaceProviderTarget; label: string }[] = [
  { id: "claude", label: "Claude Code" },
  { id: "codex", label: "Codex" },
  { id: "agy", label: "AGY" },
];

export function McpInstallDrawer({
  entry,
  existingInstall = null,
  bots = [],
  onClose,
  onInstalled,
}: McpInstallDrawerProps) {
  const client = useClient();
  const titleId = useId();
  const [step, setStep] = useState<"configure" | "confirm">("configure");
  const [configValues, setConfigValues] = useState<Record<string, string>>({});
  const [secrets, setSecrets] = useState<Record<string, string>>({});
  const [targetProviders, setTargetProviders] = useState<McpMarketplaceProviderTarget[]>([
    "claude",
  ]);
  const [targetBotIds, setTargetBotIds] = useState<string[]>([]);
  const [syncNativeFiles, setSyncNativeFiles] = useState(true);
  const [preview, setPreview] = useState<McpMarketplacePreviewResponse | null>(null);
  const [testResult, setTestResult] = useState<McpServerTestResult | null>(null);
  const [confirmedByOwner, setConfirmedByOwner] = useState(false);
  const [busyPreview, setBusyPreview] = useState(false);
  const [busyTest, setBusyTest] = useState(false);
  const [busyInstall, setBusyInstall] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!entry) {
      setSecrets({});
      setPreview(null);
      setTestResult(null);
      setConfirmedByOwner(false);
      setStep("configure");
      setError(null);
      return;
    }
    const defaults: Record<string, string> = {};
    for (const field of entry.configFields) {
      if (field.defaultValue !== undefined) {
        defaults[field.key] = field.defaultValue;
      }
    }
    setConfigValues(defaults);
    setSecrets({});
    setTargetProviders(existingInstall?.targetProviders ?? ["claude"]);
    setTargetBotIds(existingInstall?.targetBotIds ?? []);
    setSyncNativeFiles(true);
    setPreview(null);
    setTestResult(null);
    setConfirmedByOwner(false);
    setStep("configure");
    setError(null);
  }, [entry, existingInstall]);

  const missingRequired = useMemo(() => {
    if (!entry) return null;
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
  }, [entry, configValues, secrets, existingInstall]);

  if (!entry) {
    return null;
  }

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
    if (!entry) return;
    if (missingRequired) {
      setError(missingRequired);
      return;
    }
    setBusyPreview(true);
    setError(null);
    try {
      const res = await client.mcpMarketplace.preview({
        catalogId: entry.id,
        installId: existingInstall?.installId,
        configValues: trimmedConfig,
        targetProviders,
        targetBotIds,
      });
      setPreview(res);
      setConfirmedByOwner(false);
      setStep("confirm");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyPreview(false);
    }
  }

  async function handlePreviewTest() {
    if (!entry) return;
    if (!confirmedByOwner) {
      setError("연결 테스트를 실행하기 전에 소유자 확인에 체크해 주세요.");
      return;
    }
    setBusyTest(true);
    setError(null);
    try {
      const res = await client.mcpMarketplace.previewTest({
        catalogId: entry.id,
        configValues: trimmedConfig,
        secrets: trimmedSecrets,
        confirmedByOwner: true,
      });
      setTestResult(res);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyTest(false);
    }
  }

  async function handleConfirmInstall() {
    if (!preview || !confirmedByOwner || missingRequired) {
      setError("실행 미리보기를 확인하고 소유자 승인에 체크해 주세요.");
      return;
    }
    setBusyInstall(true);
    setError(null);
    try {
      const res = await client.mcpMarketplace.install({
        intentId: preview.intentId,
        expectedIntentHash: preview.intentHash,
        confirmedByOwner: true,
        secrets: trimmedSecrets,
        syncNativeFiles,
        targetProviders,
        targetBotIds,
        configValues: trimmedConfig,
      });
      setSecrets({});
      onInstalled(res.install);
      onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyInstall(false);
    }
  }

  const commandPreview =
    preview?.resolvedSpecWithoutSecrets.type === "stdio"
      ? [
          preview.resolvedSpecWithoutSecrets.command,
          ...(preview.resolvedSpecWithoutSecrets.args ?? []),
        ].join(" ")
      : (preview?.resolvedSpecWithoutSecrets.url ?? "");

  const canConfirmInstall = Boolean(
    preview && confirmedByOwner && !missingRequired && !busyInstall,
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
              onClose();
            }}
          >
            <X className="size-4" />
          </Button>
        </div>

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
                  onChange={(e) =>
                    setConfigValues((prev) => ({ ...prev, [field.key]: e.target.value }))
                  }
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
                        onChange={(e) =>
                          setSecrets((prev) => ({ ...prev, [sec.envOrHeader]: e.target.value }))
                        }
                      />
                    </div>
                  );
                })}
              </div>
            ) : null}

            <div className="flex flex-col gap-2">
              <span className="text-xs font-semibold text-fg2">연결할 코딩 에이전트</span>
              <div className="flex flex-wrap gap-2">
                {PROVIDERS.map((provider) => {
                  const active = targetProviders.includes(provider.id);
                  return (
                    <button
                      key={provider.id}
                      type="button"
                      className={
                        active
                          ? "chip border-fg/30 bg-s3 font-semibold text-fg"
                          : "chip bg-s2 text-fg3"
                      }
                      onClick={() =>
                        setTargetProviders((prev) =>
                          prev.includes(provider.id)
                            ? prev.filter((p) => p !== provider.id)
                            : [...prev, provider.id],
                        )
                      }
                    >
                      {provider.label}
                    </button>
                  );
                })}
              </div>
            </div>

            {bots.length > 0 ? (
              <div className="flex flex-col gap-2">
                <span className="text-xs font-semibold text-fg2">봇 연결</span>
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
                        onClick={() =>
                          setTargetBotIds((prev) =>
                            prev.includes(bot.botId)
                              ? prev.filter((id) => id !== bot.botId)
                              : [...prev, bot.botId],
                          )
                        }
                      >
                        이 봇에 연결 · {bot.name}
                      </button>
                    );
                  })}
                </div>
              </div>
            ) : null}

            <label className="flex cursor-pointer items-center gap-2 text-xs text-fg2">
              <input
                type="checkbox"
                checked={syncNativeFiles}
                onChange={(e) => setSyncNativeFiles(e.target.checked)}
              />
              <span>네이티브 설정 파일 동기화 (Claude / Codex / AGY)</span>
            </label>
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
                  고정 버전: <code>{preview.pinnedVersion}</code> · 허용 작업:{" "}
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
                  disabled={busyTest}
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
                  <div className="flex items-center gap-1.5 text-2xs text-[var(--done)]">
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
                  <div className="text-2xs text-[var(--failed)]">
                    연결 테스트 실패: {testResult.error}
                  </div>
                )
              ) : null}
            </div>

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
                onClick={() => {
                  setSecrets({});
                  onClose();
                }}
              >
                취소
              </Button>
              <button
                type="button"
                className="btn action"
                disabled={busyPreview}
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
                onClick={() => {
                  setStep("configure");
                  setConfirmedByOwner(false);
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

import { useCallback, useRef, useState } from "react";
import {
  type BotPinnedSkillsState,
  importBotSkillZip,
  installBotSkillRelease,
  unpinBotSkill,
} from "@/components/agents/skill-sync-api";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import {
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  AF_SURFACE_LIST,
  AF_SURFACE_WELL,
} from "./bot-design-tokens";

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunkSize = 0x8000;
  for (let offset = 0; offset < bytes.length; offset += chunkSize) {
    const slice = bytes.subarray(offset, offset + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

async function readFileAsBase64(file: File): Promise<string> {
  if (typeof file.arrayBuffer === "function") {
    const buffer = await file.arrayBuffer();
    return bytesToBase64(new Uint8Array(buffer));
  }
  return await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = reader.result;
      if (result instanceof ArrayBuffer) {
        resolve(bytesToBase64(new Uint8Array(result)));
        return;
      }
      if (typeof result === "string") {
        const comma = result.indexOf(",");
        resolve(comma >= 0 ? result.slice(comma + 1) : result);
        return;
      }
      reject(new Error("파일 내용을 읽을 수 없습니다."));
    };
    reader.onerror = () => reject(new Error("파일 읽기에 실패했습니다."));
    reader.readAsArrayBuffer(file);
  });
}

export function BotPinnedSkillsSection({
  botId,
  skillsState,
  estopActive,
  bootHold,
  onRefreshSkills,
  onMutationCompleted,
}: {
  readonly botId: string;
  readonly skillsState: BotPinnedSkillsState;
  readonly estopActive: boolean;
  readonly bootHold?: boolean;
  readonly onRefreshSkills: (targetBotId: string) => Promise<void> | void;
  readonly onMutationCompleted?: (targetBotId: string) => void;
}) {
  const { t } = useI18n();
  const disconnected = useClientDisconnected();
  const [selectedFile, setSelectedFile] = useState<File | null>(null);
  const [skillIdInput, setSkillIdInput] = useState("");
  const [releaseIdInput, setReleaseIdInput] = useState("");
  const [releaseVersionInput, setReleaseVersionInput] = useState("");
  const [releaseShaInput, setReleaseShaInput] = useState("");
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<{
    readonly tone: "ok" | "error";
    readonly text: string;
  } | null>(null);

  const mountedRef = useRef(false);
  const opGenRef = useRef(0);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const handleRootRef = useCallback((node: HTMLDetailsElement | null) => {
    mountedRef.current = node !== null;
    if (node === null) {
      opGenRef.current += 1;
    }
  }, []);

  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const stateForBot: BotPinnedSkillsState =
    skillsState.botId === botId ? skillsState : { kind: "loading", botId };

  const disabled =
    estopActive || viewOnly || Boolean(bootHold) || disconnected || busyAction !== null;
  const countBadge =
    stateForBot.kind === "ready"
      ? String(stateForBot.skills.length)
      : stateForBot.kind === "error"
        ? "오류"
        : "…";

  const handleRefresh = async () => {
    const targetBotId = botId;
    const gen = ++opGenRef.current;
    setBusyAction("refresh");
    setFeedback(null);
    try {
      await onRefreshSkills(targetBotId);
    } finally {
      if (mountedRef.current && opGenRef.current === gen) {
        setBusyAction(null);
      }
    }
  };

  const handleImport = async () => {
    if (!selectedFile) {
      setFeedback({ tone: "error", text: "등록할 스킬 ZIP 파일을 먼저 선택하세요." });
      return;
    }
    const targetBotId = botId;
    const gen = ++opGenRef.current;
    const fileToImport = selectedFile;
    const explicitSkillId = skillIdInput.trim() || undefined;
    setBusyAction("import");
    setFeedback(null);
    try {
      const zipBase64 = await readFileAsBase64(fileToImport);
      if (!mountedRef.current || opGenRef.current !== gen) return;
      const result = await importBotSkillZip(targetBotId, {
        zipBase64,
        fileName: fileToImport.name,
        skillId: explicitSkillId,
      });
      if (!mountedRef.current || opGenRef.current !== gen) return;
      if (!result.ok) {
        setFeedback({
          tone: "error",
          text: `${result.message} (${result.status > 0 ? `HTTP ${result.status} · ` : ""}${result.code})`,
        });
        return;
      }
      setSelectedFile(null);
      setSkillIdInput("");
      if (fileInputRef.current) {
        fileInputRef.current.value = "";
      }
      const installedName = result.skill?.name ?? result.skill?.skillId ?? fileToImport.name;
      const installedVersion = result.skill?.version ? ` v${result.skill.version}` : "";
      setFeedback({
        tone: "ok",
        text: `고정 완료 · ${installedName}${installedVersion} (이전 승인 세대는 자동 무효화됨)`,
      });
      await onRefreshSkills(targetBotId);
      if (!mountedRef.current || opGenRef.current !== gen) return;
      onMutationCompleted?.(targetBotId);
    } catch (err) {
      if (!mountedRef.current || opGenRef.current !== gen) return;
      setFeedback({
        tone: "error",
        text: err instanceof Error ? err.message : "스킬 ZIP 읽기에 실패했습니다.",
      });
    } finally {
      if (mountedRef.current && opGenRef.current === gen) {
        setBusyAction(null);
      }
    }
  };

  const handleUnpin = async (skillId: string) => {
    const targetBotId = botId;
    const gen = ++opGenRef.current;
    setBusyAction(`unpin:${skillId}`);
    setFeedback(null);
    try {
      const result = await unpinBotSkill(targetBotId, skillId);
      if (!mountedRef.current || opGenRef.current !== gen) return;
      if (!result.ok) {
        setFeedback({
          tone: "error",
          text: `${result.message} (${result.status > 0 ? `HTTP ${result.status} · ` : ""}${result.code})`,
        });
        return;
      }
      setFeedback({
        tone: "ok",
        text: `고정 해제 완료 · ${skillId} (이전 승인 세대는 자동 무효화됨)`,
      });
      await onRefreshSkills(targetBotId);
      if (!mountedRef.current || opGenRef.current !== gen) return;
      onMutationCompleted?.(targetBotId);
    } catch (err) {
      if (!mountedRef.current || opGenRef.current !== gen) return;
      setFeedback({
        tone: "error",
        text: err instanceof Error ? err.message : "스킬 고정 해제 중 오류가 발생했습니다.",
      });
    } finally {
      if (mountedRef.current && opGenRef.current === gen) {
        setBusyAction(null);
      }
    }
  };

  const handleInstallRelease = async () => {
    const id = releaseIdInput.trim();
    const version = releaseVersionInput.trim();
    const expectedTreeSha256 = releaseShaInput.trim().toLowerCase();
    if (!id || !version || !/^[0-9a-f]{64}$/.test(expectedTreeSha256)) {
      setFeedback({
        tone: "error",
        text: t("bots.skills.release.invalidInput"),
      });
      return;
    }
    const targetBotId = botId;
    const gen = ++opGenRef.current;
    setBusyAction("install-release");
    setFeedback(null);
    try {
      const result = await installBotSkillRelease(targetBotId, {
        id,
        version,
        expectedTreeSha256,
      });
      if (!mountedRef.current || opGenRef.current !== gen) return;
      if (!result.ok) {
        setFeedback({
          tone: "error",
          text: `${result.message} (${result.status > 0 ? `HTTP ${result.status} · ` : ""}${result.code})`,
        });
        return;
      }
      setReleaseIdInput("");
      setReleaseVersionInput("");
      setReleaseShaInput("");
      setFeedback({
        tone: "ok",
        text: t("bots.skills.release.installed", {
          id: result.installed.skillId ?? id,
          version: result.installed.version ?? version,
        }),
      });
      await onRefreshSkills(targetBotId);
      if (!mountedRef.current || opGenRef.current !== gen) return;
      onMutationCompleted?.(targetBotId);
    } catch (err) {
      if (!mountedRef.current || opGenRef.current !== gen) return;
      setFeedback({
        tone: "error",
        text: err instanceof Error ? err.message : t("bots.skills.release.installError"),
      });
    } finally {
      if (mountedRef.current && opGenRef.current === gen) {
        setBusyAction(null);
      }
    }
  };

  return (
    <details
      ref={handleRootRef}
      data-testid="inspector-disclosure-skills"
      className={`${AF_SURFACE_WELL} px-(--s3u) py-(--s2u)`}
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-(--s2u) text-2xs font-semibold text-foreground">
        <span>고정 스킬</span>
        <span
          data-testid="bot-pinned-skills-count"
          className="font-mono text-3xs text-muted-foreground tabular-nums"
        >
          {countBadge}
        </span>
      </summary>

      <div
        data-testid="inspector-panel-skills"
        className="mt-(--s3u) flex flex-col gap-(--s3u) text-2xs"
      >
        <p className="text-3xs text-muted-foreground">
          명시적으로 고정된 스킬만 서버 정책 세대에 묶입니다. 카탈로그 공개 또는 자동 추천만으로는
          비승인 스킬이 실행되지 않으며, 버전 교체·해제 시 이전 승인은 무효화됩니다.
        </p>

        <div className="flex items-center justify-between gap-(--s2u)">
          <span className="font-semibold text-foreground">명시적 고정 목록</span>
          <button
            type="button"
            data-testid="bot-skills-refresh-btn"
            disabled={busyAction !== null}
            onClick={() => void handleRefresh()}
            className={AF_BTN_SECONDARY}
          >
            동기화 새로고침
          </button>
        </div>

        <div data-testid="bot-pinned-skills-list">
          {stateForBot.kind === "loading" ? (
            <div
              data-testid="bot-pinned-skills-loading"
              className={`${AF_SURFACE_LIST} p-(--s3u) text-center text-3xs text-muted-foreground`}
            >
              고정 스킬 목록을 불러오는 중...
            </div>
          ) : stateForBot.kind === "error" ? (
            <div
              role="alert"
              data-testid="bot-pinned-skills-error"
              className="rounded-md border border-[var(--failed)]/40 bg-[var(--failed)]/10 p-(--s3u) text-3xs text-[var(--failed)]"
            >
              고정 스킬 조회 오류 ({stateForBot.status > 0 ? `HTTP ${stateForBot.status} · ` : ""}
              {stateForBot.code}): {stateForBot.message}
            </div>
          ) : stateForBot.skills.length === 0 ? (
            <div
              data-testid="bot-pinned-skills-empty"
              className={`${AF_SURFACE_LIST} p-(--s3u) text-center text-3xs text-muted-foreground`}
            >
              고정된 스킬이 없습니다. 아래에서 ZIP으로 등록하면 명시적으로 고정됩니다.
            </div>
          ) : (
            <ul className={`${AF_SURFACE_LIST} divide-y divide-[var(--line,var(--border))]`}>
              {stateForBot.skills.map((skill) => (
                <li
                  key={skill.skillId}
                  data-testid={`bot-pinned-skill-${skill.skillId}`}
                  className="flex flex-col gap-(--s1u) p-(--s3u)"
                >
                  <div className="flex items-start justify-between gap-(--s2u)">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-(--s1u)">
                        <span className="font-mono font-semibold text-foreground">
                          {skill.name}
                        </span>
                        <span className="rounded-sm border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-(--s1u) font-mono text-3xs text-foreground">
                          고정됨
                        </span>
                        {skill.withdrawn ? (
                          <span
                            data-testid={`bot-pinned-skill-withdrawn-badge-${skill.skillId}`}
                            className="rounded-sm border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-(--s1u) font-mono text-3xs font-semibold text-[var(--failed)]"
                          >
                            철회됨
                          </span>
                        ) : null}
                        {skill.version ? (
                          <span className="font-mono text-3xs text-muted-foreground">
                            v{skill.version}
                          </span>
                        ) : null}
                      </div>
                      {skill.description ? (
                        <p className="mt-(--s1u) truncate text-3xs text-muted-foreground">
                          {skill.description}
                        </p>
                      ) : null}
                      {skill.withdrawn ? (
                        <div
                          role="status"
                          data-testid={`bot-pinned-skill-withdrawn-notice-${skill.skillId}`}
                          className="mt-(--s1_5u) space-y-0.5 rounded-sm border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-(--s2u) py-(--s1_5u) text-3xs text-[var(--failed)]"
                        >
                          <p className="break-words font-medium">
                            철회된 스킬입니다 · 사유: {skill.withdrawn.reason}
                          </p>
                          {skill.withdrawn.replacement ? (
                            <p className="break-words text-foreground">
                              대체 스킬:{" "}
                              <span className="font-mono font-semibold">
                                {skill.withdrawn.replacement}
                              </span>
                            </p>
                          ) : null}
                        </div>
                      ) : null}
                    </div>
                    <button
                      type="button"
                      data-testid={`bot-unpin-skill-${skill.skillId}`}
                      disabled={disabled}
                      onClick={() => void handleUnpin(skill.skillId)}
                      className={AF_BTN_SECONDARY}
                    >
                      {busyAction === `unpin:${skill.skillId}` ? "해제 중..." : "고정 해제"}
                    </button>
                  </div>
                  <div className="font-mono text-3xs text-muted-foreground">
                    ID: {skill.skillId} · 출처: {skill.origin} · 고정자: {skill.pinnedBy}
                    {skill.treeSha256 ? ` · sha: ${skill.treeSha256.slice(0, 12)}` : ""}
                  </div>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="flex flex-col gap-(--s2u) rounded-md border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-(--s3u)">
          <span className="font-semibold text-foreground">ZIP 스킬 등록 · 버전 교체</span>
          {viewOnly ? (
            <p role="status" className="text-3xs text-muted-foreground">
              {VIEW_ONLY_CHANGE_REASON}
            </p>
          ) : null}
          <input
            ref={fileInputRef}
            type="file"
            accept=".zip,application/zip"
            aria-label="스킬 ZIP 파일"
            data-testid="bot-skill-zip-input"
            disabled={disabled}
            onChange={(event) => setSelectedFile(event.currentTarget.files?.[0] ?? null)}
            className="text-3xs text-foreground file:mr-(--s2u) file:rounded-sm file:border file:border-[var(--line,var(--border))] file:bg-[var(--s2,var(--secondary))] file:px-(--s2u) file:py-(--s1u) file:text-3xs"
          />
          <div className="flex items-center gap-(--s2u)">
            <input
              type="text"
              value={skillIdInput}
              onChange={(event) => setSkillIdInput(event.currentTarget.value)}
              placeholder="스킬 ID (선택 · 교체 시 기존 ID)"
              aria-label="스킬 ID"
              data-testid="bot-skill-id-input"
              disabled={disabled}
              className={`${AF_INPUT_CLASS} min-w-0 flex-1`}
            />
            <button
              type="button"
              data-testid="bot-skill-import-btn"
              disabled={disabled || !selectedFile}
              onClick={() => void handleImport()}
              className={AF_BTN_SECONDARY}
            >
              {busyAction === "import" ? "등록 중..." : "등록 · 고정"}
            </button>
          </div>
        </div>

        <div
          data-testid="bot-skill-release-form"
          className="flex flex-col gap-(--s2u) rounded-md border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-(--s3u)"
        >
          <span className="font-semibold text-foreground">{t("bots.skills.release.title")}</span>
          <p className="text-3xs text-muted-foreground">{t("bots.skills.release.desc")}</p>
          <div className="grid gap-(--s2u) sm:grid-cols-2">
            <input
              type="text"
              value={releaseIdInput}
              onChange={(event) => setReleaseIdInput(event.currentTarget.value)}
              placeholder={t("bots.skills.release.idPlaceholder")}
              aria-label={t("bots.skills.release.idLabel")}
              data-testid="bot-skill-release-id-input"
              disabled={disabled}
              className={`${AF_INPUT_CLASS} min-w-0 font-mono`}
            />
            <input
              type="text"
              value={releaseVersionInput}
              onChange={(event) => setReleaseVersionInput(event.currentTarget.value)}
              placeholder={t("bots.skills.release.versionPlaceholder")}
              aria-label={t("bots.skills.release.versionLabel")}
              data-testid="bot-skill-release-version-input"
              disabled={disabled}
              className={`${AF_INPUT_CLASS} min-w-0 font-mono`}
            />
          </div>
          <div className="flex items-center gap-(--s2u)">
            <input
              type="text"
              value={releaseShaInput}
              onChange={(event) => setReleaseShaInput(event.currentTarget.value)}
              placeholder={t("bots.skills.release.shaPlaceholder")}
              aria-label={t("bots.skills.release.shaLabel")}
              data-testid="bot-skill-release-sha-input"
              disabled={disabled}
              className={`${AF_INPUT_CLASS} min-w-0 flex-1 font-mono`}
            />
            <button
              type="button"
              data-testid="bot-skill-release-install-btn"
              disabled={
                disabled ||
                !releaseIdInput.trim() ||
                !releaseVersionInput.trim() ||
                !releaseShaInput.trim()
              }
              onClick={() => void handleInstallRelease()}
              className={AF_BTN_SECONDARY}
            >
              {busyAction === "install-release"
                ? t("bots.skills.release.installing")
                : t("bots.skills.release.installBtn")}
            </button>
          </div>
          {disconnected ? (
            <p role="status" className="text-3xs text-muted-foreground">
              {t("bots.skills.release.disconnected")}
            </p>
          ) : null}
        </div>

        {feedback ? (
          <div
            role={feedback.tone === "error" ? "alert" : "status"}
            data-testid="bot-skills-feedback"
            className={
              feedback.tone === "error"
                ? "rounded-sm border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-(--s3u) py-(--s2u) text-3xs text-[var(--failed)]"
                : "rounded-sm border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-(--s3u) py-(--s2u) text-3xs text-foreground"
            }
          >
            {feedback.text}
          </div>
        ) : null}
      </div>
    </details>
  );
}

import { useCallback, useRef, useState } from "react";
import {
  type BotPinnedSkill,
  importBotSkillZip,
  unpinBotSkill,
} from "@/components/agents/skill-sync-api";
import { AF_BTN_SECONDARY, AF_INPUT_CLASS, AF_SURFACE_LIST, ToneBadge } from "./bot-design-tokens";

export interface RecommendedSkillEntry {
  readonly name: string;
  readonly description: string;
}

interface BotPinnedSkillsSectionProps {
  readonly botId: string;
  readonly pinnedSkills: readonly BotPinnedSkill[];
  readonly recommendedSkills: readonly RecommendedSkillEntry[];
  readonly loading: boolean;
  readonly loadError: string | null;
  readonly estopActive: boolean;
  readonly bootHold: boolean;
  readonly onRefreshSkills: (targetBotId?: string) => Promise<void>;
  readonly onMutationCompleted?: () => void;
}

function bytesToBase64(bytes: Uint8Array): string {
  const chunkSize = 0x8000;
  let binary = "";
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

export function BotPinnedSkillsSection({
  botId,
  pinnedSkills,
  recommendedSkills,
  loading,
  loadError,
  estopActive,
  bootHold,
  onRefreshSkills,
  onMutationCompleted,
}: BotPinnedSkillsSectionProps) {
  const [busySkillId, setBusySkillId] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const [skillIdOverride, setSkillIdOverride] = useState("");
  const [selectedFile, setSelectedFile] = useState<File | null>(null);
  const [feedback, setFeedback] = useState<{
    readonly tone: "ok" | "error";
    readonly text: string;
  } | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const activeBotIdRef = useRef(botId);
  activeBotIdRef.current = botId;
  const mountedRef = useRef(true);
  const mutationGenRef = useRef(0);
  const handleRootRef = useCallback((node: HTMLDivElement | null) => {
    if (node) {
      mountedRef.current = true;
    } else {
      mountedRef.current = false;
      mutationGenRef.current += 1;
    }
  }, []);

  const isStale = (targetBotId: string, gen: number) =>
    !mountedRef.current || activeBotIdRef.current !== targetBotId || gen !== mutationGenRef.current;

  const mutationsDisabled = estopActive || bootHold || importing || busySkillId !== null;
  const pinnedKeySet = new Set(
    pinnedSkills.flatMap((skill) => [skill.skillId.trim(), skill.name.trim()]).filter(Boolean),
  );
  const unpinnedRecommended = recommendedSkills.filter(
    (skill) => !pinnedKeySet.has(skill.name.trim()),
  );

  const handleUnpin = async (skillId: string) => {
    const targetBotId = botId;
    const gen = ++mutationGenRef.current;
    setBusySkillId(skillId);
    setFeedback(null);
    const res = await unpinBotSkill(targetBotId, skillId);
    if (isStale(targetBotId, gen)) return;
    setBusySkillId(null);
    if (!res.ok) {
      setFeedback({ tone: "error", text: `${res.error} (${res.code})` });
      return;
    }
    setFeedback({
      tone: "ok",
      text: `${skillId} 고정을 해제했습니다. 이전 실행 승인은 무효화되었습니다.`,
    });
    await onRefreshSkills(targetBotId);
    if (isStale(targetBotId, gen)) return;
    onMutationCompleted?.();
  };

  const handleImportZip = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!selectedFile) {
      setFeedback({ tone: "error", text: "먼저 SKILL.md가 포함된 .zip 파일을 선택하세요." });
      return;
    }
    const targetBotId = botId;
    const gen = ++mutationGenRef.current;
    setImporting(true);
    setFeedback(null);
    try {
      const buf = await selectedFile.arrayBuffer();
      if (isStale(targetBotId, gen)) return;
      const zipBase64 = bytesToBase64(new Uint8Array(buf));
      const trimmedId = skillIdOverride.trim();
      const res = await importBotSkillZip(targetBotId, {
        zipBase64,
        fileName: selectedFile.name,
        ...(trimmedId ? { skillId: trimmedId } : {}),
      });
      if (isStale(targetBotId, gen)) return;
      if (!res.ok) {
        setFeedback({ tone: "error", text: `${res.error} (${res.code})` });
        return;
      }
      setSelectedFile(null);
      setSkillIdOverride("");
      if (fileInputRef.current) {
        fileInputRef.current.value = "";
      }
      setFeedback({
        tone: "ok",
        text: `${res.skill?.skillId ?? selectedFile.name} 스킬을 고정했습니다. 이전 실행 승인은 무효화되었습니다.`,
      });
      await onRefreshSkills(targetBotId);
      if (isStale(targetBotId, gen)) return;
      onMutationCompleted?.();
    } catch {
      if (isStale(targetBotId, gen)) return;
      setFeedback({ tone: "error", text: "선택한 ZIP 파일을 읽지 못했습니다." });
    } finally {
      if (!isStale(targetBotId, gen)) {
        setImporting(false);
      }
    }
  };

  return (
    <div
      ref={handleRootRef}
      data-testid="inspector-panel-skills"
      className="flex flex-col gap-(--s2u) text-2xs"
    >
      <div className="flex items-center justify-between gap-(--s2u)">
        <span className="font-semibold text-foreground">명시적 고정 ({pinnedSkills.length})</span>
        <button
          type="button"
          data-testid="bot-skills-refresh-btn"
          disabled={loading}
          onClick={() => {
            setFeedback(null);
            void onRefreshSkills(botId);
          }}
          className={AF_BTN_SECONDARY}
        >
          {loading ? "동기화 중…" : "동기화 새로고침"}
        </button>
      </div>

      <p
        data-testid="bot-skills-catalog-guard-note"
        className="rounded-md border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-(--s3u) py-(--s2u) text-2xs text-muted-foreground"
      >
        카탈로그 공개만으로 실행되지 않습니다. 명시적으로 고정한 스킬만 실행할 수 있으며, 버전
        교체·해제 시 이전 실행 승인은 자동 무효화됩니다.
      </p>

      {loadError ? (
        <p data-testid="bot-skills-load-error" className="text-2xs text-[var(--failed)]">
          {loadError}
        </p>
      ) : null}

      {feedback ? (
        <p
          data-testid={
            feedback.tone === "error" ? "bot-skills-mutation-error" : "bot-skills-mutation-ok"
          }
          className={
            feedback.tone === "error"
              ? "text-2xs text-[var(--failed)]"
              : "text-2xs text-[var(--done,var(--foreground))]"
          }
        >
          {feedback.text}
        </p>
      ) : null}

      <ul
        data-testid="bot-pinned-skills-list"
        className={`${AF_SURFACE_LIST} divide-y divide-[var(--line,var(--border))]`}
      >
        {pinnedSkills.length === 0 ? (
          <li className="p-(--s3u) text-center text-2xs text-muted-foreground">
            고정된 스킬이 없습니다.
          </li>
        ) : (
          pinnedSkills.map((skill) => (
            <li
              key={skill.skillId}
              data-testid={`bot-pinned-skill-${skill.skillId}`}
              className="flex flex-col gap-(--s1u) p-(--s3u)"
            >
              <div className="flex items-center justify-between gap-(--s2u)">
                <div className="flex min-w-0 items-center gap-(--s2u)">
                  <span className="truncate font-mono font-semibold text-foreground">
                    {skill.name}
                  </span>
                  <span data-testid="skill-origin-pinned">
                    <ToneBadge tone="done">고정됨</ToneBadge>
                  </span>
                </div>
                <button
                  type="button"
                  data-testid={`bot-unpin-skill-${skill.skillId}`}
                  disabled={mutationsDisabled}
                  onClick={() => void handleUnpin(skill.skillId)}
                  className={AF_BTN_SECONDARY}
                >
                  {busySkillId === skill.skillId ? "해제 중…" : "해제"}
                </button>
              </div>
              {skill.description ? (
                <p className="text-2xs text-muted-foreground">{skill.description}</p>
              ) : null}
              <div
                data-testid={`bot-pinned-skill-meta-${skill.skillId}`}
                className="font-mono text-3xs text-muted-foreground"
              >
                id: {skill.skillId}
                {skill.version ? ` · v${skill.version}` : ""}
                {skill.treeSha256 ? ` · sha ${skill.treeSha256.slice(0, 12)}` : ""}
                {` · 출처 ${skill.origin} · 고정 ${skill.pinnedBy}`}
              </div>
            </li>
          ))
        )}
      </ul>

      <form
        data-testid="bot-skill-import-form"
        onSubmit={(event) => void handleImportZip(event)}
        className="flex flex-col gap-(--s2u) rounded-md border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-(--s3u)"
      >
        <span className="font-semibold text-foreground">스킬 ZIP 고정 · 버전 교체</span>
        <input
          ref={fileInputRef}
          type="file"
          accept=".zip,application/zip"
          data-testid="bot-skill-zip-input"
          disabled={mutationsDisabled}
          onChange={(event) => setSelectedFile(event.currentTarget.files?.[0] ?? null)}
          className="text-2xs text-foreground file:mr-(--s2u) file:rounded-sm file:border file:border-[var(--line,var(--border))] file:bg-[var(--s2,var(--secondary))] file:px-(--s2u) file:py-(--s1u) file:text-2xs"
        />
        <div className="flex items-center gap-(--s2u)">
          <input
            type="text"
            value={skillIdOverride}
            onChange={(event) => setSkillIdOverride(event.target.value)}
            placeholder="스킬 ID (선택, 예: release-check)"
            data-testid="bot-skill-id-input"
            disabled={mutationsDisabled}
            className={`${AF_INPUT_CLASS} min-w-0 flex-1 font-mono text-2xs`}
          />
          <button
            type="submit"
            data-testid="bot-skill-import-submit"
            disabled={mutationsDisabled || !selectedFile}
            className={AF_BTN_SECONDARY}
          >
            {importing ? "고정 중…" : "ZIP 고정"}
          </button>
        </div>
      </form>

      <div className="flex flex-col gap-(--s1u)">
        <span className="font-semibold text-muted-foreground">
          자동 추천 · 카탈로그 ({unpinnedRecommended.length}) · 미고정
        </span>
        <ul
          data-testid="bot-recommended-skills-list"
          className={`${AF_SURFACE_LIST} divide-y divide-[var(--line,var(--border))]`}
        >
          {unpinnedRecommended.length === 0 ? (
            <li className="p-(--s2u) text-center text-2xs text-muted-foreground">
              미고정 추천 스킬이 없습니다.
            </li>
          ) : (
            unpinnedRecommended.map((skill) => (
              <li
                key={skill.name}
                data-testid={`bot-recommended-skill-${skill.name}`}
                className="flex flex-col gap-(--s1u) p-(--s2u)"
              >
                <div className="flex items-center justify-between gap-(--s2u)">
                  <span className="font-mono text-2xs font-semibold text-muted-foreground">
                    /skill:{skill.name}
                  </span>
                  <span data-testid="skill-origin-recommended">
                    <ToneBadge tone="idle">자동 추천 · 미고정</ToneBadge>
                  </span>
                </div>
                {skill.description ? (
                  <p className="text-2xs text-muted-foreground">{skill.description}</p>
                ) : null}
              </li>
            ))
          )}
        </ul>
      </div>
    </div>
  );
}

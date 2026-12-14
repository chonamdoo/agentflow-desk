import { QueryClient, QueryClientContext, useQuery } from "@tanstack/react-query";
import { Link, useRouter } from "@tanstack/react-router";
import { useContext, useState } from "react";
import {
  deleteBotToneFile,
  fetchBotToneFile,
  patchBotPersona,
  saveBotToneFile,
} from "./bot-c10-chat-api";
import {
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  AF_SURFACE_WELL,
} from "./bot-design-tokens";

export interface BotC10PersonaPanelProps {
  readonly botId: string;
  readonly initialRole: string;
  readonly initialInstructionsMd: string | null | undefined;
  readonly estopActive: boolean;
  readonly bootHold: boolean;
  readonly onRefreshWorkspace?: () => void;
}

interface CommittedPersona {
  readonly role: string;
  readonly instructionsMd: string;
  readonly baseRole: string;
  readonly baseInstructionsMd: string;
}

export function BotC10PersonaPanel({
  botId,
  initialRole,
  initialInstructionsMd,
  estopActive,
  bootHold,
  onRefreshWorkspace,
}: BotC10PersonaPanelProps) {
  const router = useRouter({ warn: false });
  const contextClient = useContext(QueryClientContext);
  const [fallbackClient] = useState(
    () => new QueryClient({ defaultOptions: { queries: { retry: false } } }),
  );
  const activeClient = contextClient ?? fallbackClient;

  const toneQuery = useQuery(
    {
      queryKey: ["bot-tone-file", botId],
      queryFn: ({ signal }) => fetchBotToneFile(botId, signal),
      staleTime: 0,
      refetchOnMount: "always",
      refetchOnWindowFocus: false,
      retry: false,
    },
    activeClient,
  );

  const [roleDraft, setRoleDraft] = useState<string | null>(null);
  const [instructionsDraft, setInstructionsDraft] = useState<string | null>(null);
  const [committedPersona, setCommittedPersona] = useState<CommittedPersona | null>(null);
  const [toneFileNameDraft, setToneFileNameDraft] = useState<string | null>(null);
  const [toneContentDraft, setToneContentDraft] = useState<string | null>(null);
  const [personaBusy, setPersonaBusy] = useState(false);
  const [personaError, setPersonaError] = useState<string | null>(null);
  const [personaSaved, setPersonaSaved] = useState<string | null>(null);
  const [toneBusy, setToneBusy] = useState(false);
  const [toneError, setToneError] = useState<string | null>(null);
  const [toneSaved, setToneSaved] = useState<string | null>(null);

  const serverInstructions = initialInstructionsMd ?? "";
  const effectiveCommitted =
    committedPersona &&
    committedPersona.baseRole === initialRole &&
    committedPersona.baseInstructionsMd === serverInstructions
      ? committedPersona
      : null;

  const roleValue = roleDraft ?? effectiveCommitted?.role ?? initialRole;
  const instructionsValue =
    instructionsDraft ?? effectiveCommitted?.instructionsMd ?? serverInstructions;
  const activeTone = toneQuery.isError ? null : (toneQuery.data ?? null);
  const toneFileName = toneFileNameDraft ?? activeTone?.fileName ?? "tone.md";
  const toneContent = toneContentDraft ?? activeTone?.content ?? "";
  const toneLoadError =
    toneQuery.isError && toneQuery.error instanceof Error
      ? toneQuery.error.message
      : toneQuery.isError
        ? "봇 말투를 불러오지 못했습니다."
        : null;
  const visibleToneError = toneError ?? toneLoadError;
  const toneStatusLabel = toneQuery.isPending
    ? "불러오는 중..."
    : toneQuery.isError
      ? "불러오기 실패"
      : activeTone
        ? `${activeTone.fileName} · ${activeTone.sha256.slice(0, 8)}`
        : "미설정";
  const locked = estopActive || bootHold;

  const handleSavePersona = async () => {
    const trimmedRole = roleValue.trim();
    if (!trimmedRole) {
      setPersonaError("역할을 입력해 주세요.");
      setPersonaSaved(null);
      return;
    }
    setPersonaBusy(true);
    setPersonaError(null);
    setPersonaSaved(null);
    const trimmedInstructions = instructionsValue.trim();
    const result = await patchBotPersona(botId, {
      role: trimmedRole,
      instructionsMd: trimmedInstructions,
    });
    setPersonaBusy(false);
    if (!result.ok) {
      setPersonaError(result.error);
      return;
    }
    const confirmedRole = (result.bot.role ?? "").trim();
    const confirmedInstructions = (result.bot.instructionsMd ?? "").trim();
    if (confirmedRole !== trimmedRole || confirmedInstructions !== trimmedInstructions) {
      setPersonaError("서버 응답이 요청한 역할·전용 지침과 일치하지 않습니다.");
      return;
    }
    setCommittedPersona({
      role: confirmedRole,
      instructionsMd: confirmedInstructions,
      baseRole: initialRole,
      baseInstructionsMd: serverInstructions,
    });
    setRoleDraft(null);
    setInstructionsDraft(null);
    setPersonaSaved(
      confirmedInstructions.length > 0
        ? "봇 역할과 전용 지침을 저장했습니다. 다음 턴부터 적용됩니다."
        : "봇 역할 저장과 전용 지침 비우기를 완료했습니다. 다음 턴부터 적용됩니다.",
    );
    onRefreshWorkspace?.();
  };

  const handleSaveTone = async () => {
    if (!toneContent.trim()) {
      setToneError("말투 내용을 입력해 주세요.");
      setToneSaved(null);
      return;
    }
    setToneBusy(true);
    setToneError(null);
    setToneSaved(null);
    const result = await saveBotToneFile(botId, {
      fileName: toneFileName.trim() || "tone.md",
      content: toneContent,
    });
    setToneBusy(false);
    if (!result.ok) {
      setToneError(result.error);
      return;
    }
    activeClient.setQueryData(["bot-tone-file", botId], result.tone);
    setToneFileNameDraft(null);
    setToneContentDraft(null);
    setToneSaved(`봇 말투(${result.tone.fileName})를 저장했습니다. 다음 턴부터 적용됩니다.`);
    await activeClient.invalidateQueries({ queryKey: ["bot-tone-file", botId] });
    onRefreshWorkspace?.();
  };

  const handleDeleteTone = async () => {
    setToneBusy(true);
    setToneError(null);
    setToneSaved(null);
    const result = await deleteBotToneFile(botId);
    setToneBusy(false);
    if (!result.ok) {
      setToneError(result.error);
      return;
    }
    activeClient.setQueryData(["bot-tone-file", botId], null);
    setToneFileNameDraft(null);
    setToneContentDraft(null);
    setToneSaved("봇 전용 말투를 제거했습니다.");
    await activeClient.invalidateQueries({ queryKey: ["bot-tone-file", botId] });
    onRefreshWorkspace?.();
  };

  const settingsLinkClass =
    "shrink-0 t-3xs font-medium text-muted-foreground underline-offset-2 hover:text-foreground hover:underline";

  return (
    <div
      data-testid="bot-c10-persona-panel"
      className="flex flex-col gap-[var(--s2_5u)] rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-[var(--s3u)]"
    >
      <div
        data-testid="bot-c10-user-instructions-scope"
        className={`${AF_SURFACE_WELL} flex flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s2_5u)] py-[var(--s2u)] t-2xs`}
      >
        <div className="min-w-0 flex-1">
          <p className="font-semibold text-foreground">사용자 공통 지침과 분리됨</p>
          <p className="t-3xs text-muted-foreground">
            사용자 공통 지침(INSTRUCTIONS.md·공통 말투)은 설정에서 관리하며, 아래 설정은 이 봇
            전용으로만 적용됩니다.
          </p>
        </div>
        {router ? (
          <Link
            to="/settings"
            data-testid="bot-c10-global-settings-link"
            className={settingsLinkClass}
          >
            공통 설정 →
          </Link>
        ) : (
          <a
            href="/settings"
            data-testid="bot-c10-global-settings-link"
            className={settingsLinkClass}
          >
            공통 설정 →
          </a>
        )}
      </div>

      <div className="flex flex-col gap-[var(--s1_5u)]">
        <label
          htmlFor={`bot-c10-role-${botId}`}
          className="t-3xs font-bold tracking-[0.06em] text-muted-foreground uppercase"
        >
          봇 역할
        </label>
        <input
          id={`bot-c10-role-${botId}`}
          data-testid="bot-c10-role-input"
          type="text"
          value={roleValue}
          disabled={locked || personaBusy}
          onChange={(event) => {
            setRoleDraft(event.target.value);
            setPersonaSaved(null);
          }}
          placeholder="예: 릴리스 점검 담당"
          className={`${AF_INPUT_CLASS} py-[var(--s1_5u)] text-xs`}
        />
        <label
          htmlFor={`bot-c10-instructions-${botId}`}
          className="mt-[var(--s1u)] t-3xs font-bold tracking-[0.06em] text-muted-foreground uppercase"
        >
          이 봇 전용 지침
        </label>
        <textarea
          id={`bot-c10-instructions-${botId}`}
          data-testid="bot-c10-instructions-input"
          rows={3}
          value={instructionsValue}
          disabled={locked || personaBusy}
          onChange={(event) => {
            setInstructionsDraft(event.target.value);
            setPersonaSaved(null);
          }}
          placeholder="이 봇에만 적용할 역할 지침을 입력하세요."
          className={`${AF_INPUT_CLASS} resize-y py-[var(--s1_5u)] text-xs`}
        />
        <div className="flex flex-wrap items-center justify-end gap-[var(--s2u)] pt-[var(--s0_5u)]">
          <button
            type="button"
            data-testid="bot-c10-persona-save-btn"
            disabled={locked || personaBusy}
            onClick={() => void handleSavePersona()}
            className={`${AF_BTN_SECONDARY} px-[var(--s2_5u)] py-[var(--s1u)] t-2xs`}
          >
            {personaBusy ? "저장 중..." : "역할 · 전용 지침 저장"}
          </button>
        </div>
        {personaError ? (
          <p
            role="alert"
            data-testid="bot-c10-persona-error"
            className="t-3xs text-[var(--failed,var(--status-failed))]"
          >
            {personaError}
          </p>
        ) : null}
        {personaSaved ? (
          <p
            role="status"
            data-testid="bot-c10-persona-saved"
            className="t-3xs text-muted-foreground"
          >
            {personaSaved}
          </p>
        ) : null}
      </div>

      <div className="flex flex-col gap-[var(--s1_5u)] border-t border-[var(--line,var(--border))] pt-[var(--s2_5u)]">
        <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
          <label
            htmlFor={`bot-c10-tone-content-${botId}`}
            className="t-3xs font-bold tracking-[0.06em] text-muted-foreground uppercase"
          >
            이 봇 말투 지침
          </label>
          <span data-testid="bot-c10-tone-status" className="font-mono t-3xs text-muted-foreground">
            {toneStatusLabel}
          </span>
        </div>
        <input
          aria-label="말투 파일명"
          data-testid="bot-c10-tone-filename"
          type="text"
          value={toneFileName}
          disabled={locked || toneBusy}
          onChange={(event) => {
            setToneFileNameDraft(event.target.value);
            setToneSaved(null);
          }}
          placeholder="tone.md"
          className={`${AF_INPUT_CLASS} py-[var(--s1u)] font-mono t-2xs`}
        />
        <textarea
          id={`bot-c10-tone-content-${botId}`}
          data-testid="bot-c10-tone-content"
          rows={3}
          value={toneContent}
          disabled={locked || toneBusy}
          onChange={(event) => {
            setToneContentDraft(event.target.value);
            setToneSaved(null);
          }}
          placeholder="예: 모든 답변 끝에 [TONE-OK] 표식을 붙이고 존댓말로 간결하게 답하세요."
          className={`${AF_INPUT_CLASS} resize-y py-[var(--s1_5u)] text-xs`}
        />
        <div className="flex flex-wrap items-center justify-end gap-[var(--s2u)] pt-[var(--s0_5u)]">
          {activeTone ? (
            <button
              type="button"
              data-testid="bot-c10-tone-delete-btn"
              disabled={locked || toneBusy}
              onClick={() => void handleDeleteTone()}
              className={`${AF_BTN_DANGER} px-[var(--s2_5u)] py-[var(--s1u)] t-2xs`}
            >
              말투 제거
            </button>
          ) : null}
          <button
            type="button"
            data-testid="bot-c10-tone-save-btn"
            disabled={locked || toneBusy}
            onClick={() => void handleSaveTone()}
            className={`${AF_BTN_SECONDARY} px-[var(--s2_5u)] py-[var(--s1u)] t-2xs`}
          >
            {toneBusy ? "저장 중..." : "말투 저장"}
          </button>
        </div>
        {visibleToneError ? (
          <p
            role="alert"
            data-testid="bot-c10-tone-error"
            className="t-3xs text-[var(--failed,var(--status-failed))]"
          >
            {visibleToneError}
          </p>
        ) : null}
        {toneSaved ? (
          <p role="status" data-testid="bot-c10-tone-saved" className="t-3xs text-muted-foreground">
            {toneSaved}
          </p>
        ) : null}
      </div>
    </div>
  );
}

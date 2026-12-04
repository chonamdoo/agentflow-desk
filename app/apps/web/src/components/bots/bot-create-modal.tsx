import {
  BOT_BROWSER_INTERACT_CAPABILITY,
  BOT_BROWSER_READ_CAPABILITY,
  type BotCreateOptions,
  type BotExecHost,
  type BringItOverSource,
} from "@codeden/contracts";
import { type FormEvent, useEffect, useState } from "react";
import { BotCharacter } from "./bot-character";
import { BotCreateSelectors } from "./bot-create-selectors";
import { generateSlugSalt, resolveAutoSlug } from "./bot-create-slug";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  ToneBadge,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import { BotImportBanner } from "./bot-import-banner";
import {
  type BringItOverPreviewResponse,
  draftBotFromSentence,
  fetchBotCreateOptions,
} from "./bot-templates-api";

export interface CreateBotFormValues {
  readonly displayName: string;
  readonly slug: string;
  readonly role: string;
  readonly kind: "primary" | "specialist";
  readonly autonomyLevel: 0 | 1 | 2 | 3;
  readonly writeMode?: "read_only" | "workspace_write";
  readonly execTier: 1 | 2;
  readonly instructionsMd?: string;
  readonly avatarSeed?: string;
  readonly execHostId?: string;
  readonly agentHarness?: string;
  readonly model?: string;
  readonly originTemplateId?: string;
  readonly capabilities?: ReadonlyArray<{
    readonly capability: string;
    readonly scopeJson?: string;
  }>;
}

export interface BotCreateModalProps {
  readonly open: boolean;
  readonly busy?: boolean;
  readonly error?: string | null;
  readonly initialHosts?: readonly BotExecHost[];
  readonly initialAgents?: BotCreateOptions["agents"];
  readonly initialImportCandidates?: readonly BringItOverSource[];
  readonly initialDraft?: {
    readonly displayName: string;
    readonly role: string;
    readonly instructionsMd?: string;
    readonly originTemplateId?: string;
  } | null;
  readonly onOpenTemplates?: () => void;
  readonly onSubmit: (values: CreateBotFormValues) => void;
  readonly onCancel: () => void;
}

const CREATE_AUTONOMY_BADGES: Record<0 | 1 | 2 | 3, string> = {
  0: "매번 확인",
  1: "위험할 때만 확인",
  2: "바로 실행",
  3: "바로 실행 (작업 맡기기)",
};

const QUICK_NL_CHIPS: ReadonlyArray<{
  readonly label: string;
  readonly prompt: string;
  readonly displayName: string;
  readonly role: string;
  readonly suggestedTrigger: string;
}> = [
  {
    label: "PR 체크리스트 정리",
    prompt: "열린 PR을 살펴보고 리뷰 체크리스트를 정리해줘",
    displayName: "PR 리뷰 도우미",
    role: "PR 변경점을 확인하고 리뷰 체크리스트 초안을 정리합니다",
    suggestedTrigger: "첫 대화 시 확인",
  },
  {
    label: "매일 아침 요약",
    prompt: "매일 아침 9시에 확인이 필요한 항목을 요약해줘",
    displayName: "데일리 브리핑 봇",
    role: "매일 확인이 필요한 항목을 모아 요약을 준비합니다",
    suggestedTrigger: "멈춤 상태의 일정 초안",
  },
  {
    label: "릴리스 노트 초안",
    prompt: "최근 커밋과 PR을 모아 릴리스 노트 초안을 작성해줘",
    displayName: "릴리스 노트 도우미",
    role: "변경 사항을 분류해 릴리스 노트 초안을 만듭니다",
    suggestedTrigger: "직접 실행 시 시작",
  },
];

const CREATE_WRITE_MODES: ReadonlyArray<{
  readonly mode: "read_only" | "workspace_write";
  readonly title: string;
  readonly description: string;
}> = [
  {
    mode: "read_only",
    title: "읽기 전용",
    description: "파일을 읽고 분석·초안만 작성합니다",
  },
  {
    mode: "workspace_write",
    title: "작업 폴더 수정",
    description: "연결된 프로젝트나 전용 폴더의 파일을 수정합니다",
  },
];

const AVATAR_STYLE_SALTS = ["alpha", "orbit", "mint", "ember"] as const;

export function BotCreateModal({
  open,
  busy = false,
  error = null,
  initialHosts,
  initialAgents,
  initialImportCandidates,
  initialDraft = null,
  onOpenTemplates,
  onSubmit,
  onCancel,
}: BotCreateModalProps) {
  const [slugSalt] = useState(generateSlugSalt);
  const [displayName, setDisplayName] = useState(initialDraft?.displayName ?? "");
  const [slugTouched, setSlugTouched] = useState(false);
  const [slug, setSlug] = useState("");
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [role, setRole] = useState(initialDraft?.role ?? "");
  const [kind, setKind] = useState<"primary" | "specialist">("specialist");
  const [autonomyLevel, setAutonomyLevel] = useState<0 | 1 | 2 | 3>(
    initialDraft?.originTemplateId ? 0 : 1,
  );
  const [writeMode, setWriteMode] = useState<"read_only" | "workspace_write">("read_only");
  const [execTier, setExecTier] = useState<1 | 2>(1);
  const [instructionsMd, setInstructionsMd] = useState(initialDraft?.instructionsMd ?? "");
  const [avatarStyleSalt, setAvatarStyleSalt] = useState<string>(AVATAR_STYLE_SALTS[0]);
  const [nlSentence, setNlSentence] = useState("");
  const [nlHint, setNlHint] = useState<string | null>(null);
  const [nlSuggestedPermission, setNlSuggestedPermission] = useState<0 | 1 | 2 | 3 | null>(null);
  const [nlSuggestedTools, setNlSuggestedTools] = useState<readonly string[]>([]);
  const [nlBusy, setNlBusy] = useState(false);
  const [hosts, setHosts] = useState<readonly BotExecHost[]>(
    initialHosts ?? [
      {
        hostId: "local",
        kind: "local",
        label: "로컬 Mac (macOS)",
        address: "127.0.0.1",
        state: "ready",
        selectable: true,
      },
    ],
  );
  const [agents, setAgents] = useState<BotCreateOptions["agents"]>(initialAgents ?? []);
  const [importCandidates, setImportCandidates] = useState<readonly BringItOverSource[]>(
    initialImportCandidates ?? [],
  );
  const [selectedHostId, setSelectedHostId] = useState("local");
  const [selectedAgentHarness, setSelectedAgentHarness] = useState(
    initialAgents?.[0]?.harness ?? "",
  );
  const [preferredModel, setPreferredModel] = useState("");
  const [importedOriginTemplateId, setImportedOriginTemplateId] = useState<string | undefined>(
    initialDraft?.originTemplateId,
  );
  const originTemplateId = initialDraft?.originTemplateId ?? importedOriginTemplateId;
  const [browserReadEnabled, setBrowserReadEnabled] = useState(false);
  const [browserInteractEnabled, setBrowserInteractEnabled] = useState(false);

  useEffect(() => {
    if (!open || (initialHosts && initialAgents && initialImportCandidates)) {
      return;
    }
    let active = true;
    fetchBotCreateOptions()
      .then((opts) => {
        if (!active || !opts) return;
        if (!initialHosts && Array.isArray(opts.hosts)) {
          setHosts(opts.hosts);
        }
        if (!initialAgents && Array.isArray(opts.agents)) {
          setAgents(opts.agents);
          const firstHarness = opts.agents[0]?.harness ?? "";
          setSelectedAgentHarness((prev) => prev || firstHarness);
        }
        if (!initialImportCandidates && Array.isArray(opts.importCandidates)) {
          setImportCandidates(opts.importCandidates);
        }
      })
      .catch(() => {
        if (!active) return;
      });
    return () => {
      active = false;
    };
  }, [open, initialHosts, initialAgents, initialImportCandidates]);

  if (!open) return null;

  const effectiveSlug = slugTouched ? slug : resolveAutoSlug(displayName, slugSalt);
  const effectiveAvatarSeed = `${displayName || effectiveSlug || "new-bot"}:${avatarStyleSalt}`;
  const duplicateSlugError = Boolean(error && /already exists|bot_already_exists|409/i.test(error));
  const canSubmit =
    !busy &&
    displayName.trim().length > 0 &&
    /^[a-z0-9][a-z0-9-]{1,30}$/.test(effectiveSlug) &&
    role.trim().length > 0;

  const handleApplyNlDraft = async () => {
    const trimmed = nlSentence.trim();
    if (!trimmed || nlBusy) return;
    setNlBusy(true);
    try {
      const res = await draftBotFromSentence(trimmed);
      const draft = res?.draft;
      if (draft) {
        if (draft.displayName) setDisplayName(draft.displayName);
        if (draft.role) setRole(draft.role);
        if (draft.instructionsMd) setInstructionsMd(draft.instructionsMd);
        const triggers = Array.isArray(draft.suggestedTriggers) ? draft.suggestedTriggers : [];
        const triggerLabel = triggers[0]?.label ?? "첫 대화 시 확인";
        const tools = Array.isArray(draft.suggestedTools) ? draft.suggestedTools : [];
        setNlSuggestedTools(tools);
        const perm =
          draft.suggestedPermission === 0 ||
          draft.suggestedPermission === 1 ||
          draft.suggestedPermission === 2 ||
          draft.suggestedPermission === 3
            ? draft.suggestedPermission
            : null;
        setNlSuggestedPermission(perm);
        setNlHint(
          `제안된 시작 방식: ${triggerLabel} · 권한은 선택한 수준(${CREATE_AUTONOMY_BADGES[autonomyLevel]})을 그대로 유지합니다.`,
        );
      }
    } catch {
      setDisplayName(trimmed.slice(0, 28));
      setRole(trimmed.slice(0, 200));
      setInstructionsMd(`# 작업 요청\n\n${trimmed}`);
      setNlSuggestedPermission(null);
      setNlSuggestedTools([]);
      setNlHint(
        `초안이 채워졌습니다. 권한은 선택한 수준(${CREATE_AUTONOMY_BADGES[autonomyLevel]})을 그대로 유지합니다.`,
      );
    } finally {
      setNlBusy(false);
    }
  };

  const handleApplyImport = (preview: BringItOverPreviewResponse) => {
    if (preview.suggestedName) {
      setDisplayName(preview.suggestedName);
    }
    if (preview.suggestedSummary) {
      setRole(preview.suggestedSummary);
    }
    if (preview.suggestedInstructionsMd) {
      setInstructionsMd(preview.suggestedInstructionsMd);
    }
    setAutonomyLevel(0);
    setWriteMode("read_only");
    setNlSuggestedPermission(null);
    setBrowserReadEnabled(false);
    setBrowserInteractEnabled(false);
    setImportedOriginTemplateId(preview.sourceId ? `import:${preview.sourceId}` : undefined);
  };

  const handleSubmit = (event: FormEvent) => {
    event.preventDefault();
    if (!canSubmit) return;
    const isImportedOrigin = Boolean(originTemplateId);
    const capabilities =
      !isImportedOrigin && browserReadEnabled
        ? [
            { capability: BOT_BROWSER_READ_CAPABILITY, scopeJson: '{"enabled":true}' },
            ...(browserInteractEnabled
              ? [{ capability: BOT_BROWSER_INTERACT_CAPABILITY, scopeJson: "{}" }]
              : []),
          ]
        : [];
    onSubmit({
      displayName: displayName.trim(),
      slug: effectiveSlug,
      role: role.trim(),
      kind,
      autonomyLevel: isImportedOrigin ? 0 : autonomyLevel,
      writeMode: isImportedOrigin ? "read_only" : writeMode,
      execTier,
      avatarSeed: effectiveAvatarSeed,
      execHostId: selectedHostId,
      capabilities,
      ...(selectedAgentHarness ? { agentHarness: selectedAgentHarness } : {}),
      ...(preferredModel.trim() ? { model: preferredModel.trim() } : {}),
      ...(originTemplateId ? { originTemplateId } : {}),
      ...(instructionsMd.trim().length > 0 ? { instructionsMd: instructionsMd.trim() } : {}),
    });
  };

  const effectiveBrowserRead = !originTemplateId && browserReadEnabled;
  const effectiveBrowserInteract = effectiveBrowserRead && browserInteractEnabled;
  const effectiveWriteMode: "read_only" | "workspace_write" = originTemplateId
    ? "read_only"
    : writeMode;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-[2px]">
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Create Bot"
        data-testid="bot-create-modal"
        className="flex max-h-[90dvh] w-full max-w-[640px] flex-col gap-3.5 overflow-y-auto rounded-[16px] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-5 pb-7 text-foreground shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_22px_54px_-16px_oklch(0_0_0/68%)] scroll-pb-7 scroll-thin"
      >
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2.5">
            <BotCharacter
              seed={effectiveAvatarSeed}
              state="IDLE"
              size={30}
              ground="var(--s1, var(--card))"
            />
            <h2 className="text-[15.5px] font-semibold tracking-tight">새 봇</h2>
          </div>
          <ToneBadge tone="idle" glyph="shield">
            {autonomyLevel === 0 ? "물어보는 상태로" : CREATE_AUTONOMY_BADGES[autonomyLevel]}
          </ToneBadge>
        </div>

        <BotImportBanner candidates={importCandidates} onApplyImport={handleApplyImport} />

        {error ? (
          <div
            role="alert"
            data-testid="bot-create-error"
            style={toneSurfaceStyle("failed")}
            className="rounded-[12px] px-3 py-2 text-xs text-[var(--failed,var(--status-failed))]"
          >
            {error}
          </div>
        ) : null}

        <div className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3 text-xs">
          <span className="font-semibold text-muted-foreground">한 문장으로 초안 채우기</span>
          <div className="flex gap-1.5">
            <input
              type="text"
              aria-label="한 문장 설명"
              value={nlSentence}
              onChange={(e) => setNlSentence(e.target.value)}
              placeholder="예: 매일 아침 열린 PR과 놓친 알림을 정리해줘"
              className={AF_INPUT_CLASS}
            />
            <button
              type="button"
              data-testid="bot-nl-draft-btn"
              disabled={nlBusy || !nlSentence.trim()}
              onClick={() => {
                void handleApplyNlDraft();
              }}
              className={`${AF_BTN_SECONDARY} shrink-0 px-3`}
            >
              {nlBusy ? "채우는 중..." : "초안 채우기"}
            </button>
          </div>
          <div className="flex flex-wrap gap-1.5">
            {QUICK_NL_CHIPS.map((chip) => (
              <button
                key={chip.label}
                type="button"
                data-testid={`nl-chip-${chip.label}`}
                onClick={() => {
                  setNlSentence(chip.prompt);
                  setDisplayName(chip.displayName);
                  setRole(chip.role);
                  setInstructionsMd(`# ${chip.displayName}\n\n${chip.prompt}`);
                  setNlHint(
                    `추천 시작: ${chip.suggestedTrigger} · 권한(${CREATE_AUTONOMY_BADGES[autonomyLevel]})은 자동으로 올라가지 않습니다.`,
                  );
                }}
                className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2.5 py-0.5 text-[10.5px] text-muted-foreground hover:border-[var(--accent)] hover:text-foreground"
              >
                {chip.label}
              </button>
            ))}
          </div>
          {nlHint ? (
            <div className="flex flex-wrap items-center gap-2">
              <p data-testid="bot-nl-hint" className="text-[11px] text-muted-foreground">
                {nlHint}
              </p>
              {!originTemplateId &&
              nlSuggestedPermission !== null &&
              nlSuggestedPermission !== autonomyLevel ? (
                <button
                  type="button"
                  data-testid="bot-nl-permission-chip"
                  onClick={() => setAutonomyLevel(nlSuggestedPermission)}
                  className="rounded-full border border-[var(--accent)] bg-[var(--s2,var(--secondary))] px-2.5 py-0.5 text-[10.5px] font-medium text-foreground hover:opacity-90"
                >
                  제안 권한 적용: {CREATE_AUTONOMY_BADGES[nlSuggestedPermission]}
                </button>
              ) : null}
              {nlSuggestedTools.map((tool) => (
                <span
                  key={tool}
                  className="rounded-full border border-[var(--line,var(--border))] px-2 py-0.5 font-mono text-[10px] text-muted-foreground"
                >
                  {tool}
                </span>
              ))}
            </div>
          ) : null}
        </div>

        <form onSubmit={handleSubmit} className="flex flex-col gap-3 text-xs">
          <div className="flex items-center justify-between gap-2">
            <span className="font-semibold text-muted-foreground">아바타 스타일</span>
            <div className="flex items-center gap-1.5">
              {AVATAR_STYLE_SALTS.map((salt) => (
                <button
                  key={salt}
                  type="button"
                  aria-label={`아바타 ${salt}`}
                  onClick={() => setAvatarStyleSalt(salt)}
                  className={`rounded-[9px] border p-1 ${
                    avatarStyleSalt === salt
                      ? "border-[var(--accent)] bg-[var(--s2,var(--secondary))]"
                      : "border-[var(--line,var(--border))]"
                  }`}
                >
                  <BotCharacter
                    seed={`${displayName || effectiveSlug || "new-bot"}:${salt}`}
                    state="IDLE"
                    size={22}
                    ground="var(--s2, var(--secondary))"
                  />
                </button>
              ))}
            </div>
          </div>

          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">이름</span>
            <input
              type="text"
              aria-label="Bot display name"
              value={displayName}
              onChange={(e) => setDisplayName(e.target.value)}
              placeholder="예: 코딩 도우미"
              className={AF_INPUT_CLASS}
            />
          </label>

          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">무엇을 하는 봇인가요</span>
            <input
              type="text"
              aria-label="Bot role"
              value={role}
              onChange={(e) => setRole(e.target.value)}
              placeholder="누구이고 무엇을 하는지 한두 문장으로"
              className={AF_INPUT_CLASS}
            />
            <span className="text-[10.5px] leading-[1.4] text-muted-foreground">
              이 글이 봇의 지시문이 됩니다. 나중에 고칠 수 있습니다.
            </span>
          </label>

          <BotCreateSelectors
            hosts={hosts}
            selectedHostId={selectedHostId}
            onSelectHostId={setSelectedHostId}
            onHostRegistered={(host) => setHosts((prev) => [...prev, host])}
            agents={agents}
            selectedAgentHarness={selectedAgentHarness}
            onSelectAgentHarness={setSelectedAgentHarness}
          />

          <div
            data-testid="create-bot-write-mode-section"
            className="flex flex-col gap-2 rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
          >
            <span className="font-semibold text-muted-foreground">파일 권한</span>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {CREATE_WRITE_MODES.map((option) => {
                const selected = effectiveWriteMode === option.mode;
                const disabled = Boolean(originTemplateId) && option.mode === "workspace_write";
                return (
                  <button
                    key={option.mode}
                    type="button"
                    data-testid={`create-bot-write-mode-${option.mode}`}
                    aria-pressed={selected}
                    disabled={disabled}
                    onClick={() => setWriteMode(option.mode)}
                    className={`flex flex-col gap-0.5 rounded-[var(--r-sm,7px)] border px-2.5 py-2 text-left transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${
                      selected
                        ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] text-foreground"
                        : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] text-muted-foreground hover:text-foreground"
                    }`}
                  >
                    <span className="text-[11.5px] font-semibold text-foreground">
                      {option.title}
                    </span>
                    <span className="text-[10.5px] leading-[1.4] text-muted-foreground">
                      {option.description}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>

          <div
            data-testid="create-bot-browser-section"
            className="flex flex-col gap-2 rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
          >
            <div className="flex items-center justify-between gap-2">
              <span className="font-semibold text-muted-foreground">내장 브라우저</span>
              <span
                data-testid="create-bot-browser-availability-pill"
                className="rounded-[var(--r-pill,999px)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 text-[10px] font-medium text-muted-foreground"
              >
                로컬 · 클라우드 지원
              </span>
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <button
                type="button"
                data-testid="create-bot-browser-read-toggle"
                aria-pressed={effectiveBrowserRead}
                disabled={Boolean(originTemplateId)}
                onClick={() => {
                  setBrowserReadEnabled((prev) => {
                    const next = !prev;
                    if (!next) {
                      setBrowserInteractEnabled(false);
                    }
                    return next;
                  });
                }}
                className={`flex items-center justify-between gap-2 rounded-[var(--r-sm,7px)] border px-2.5 py-2 text-left transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${
                  effectiveBrowserRead
                    ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] font-semibold text-foreground"
                    : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] text-muted-foreground hover:text-foreground"
                }`}
              >
                <span>내장 브라우저</span>
                <span className="text-[10.5px]">{effectiveBrowserRead ? "켜짐" : "꺼짐"}</span>
              </button>
              <button
                type="button"
                data-testid="create-bot-browser-interact-toggle"
                aria-pressed={effectiveBrowserInteract}
                disabled={Boolean(originTemplateId) || !effectiveBrowserRead}
                onClick={() => {
                  if (!effectiveBrowserRead) return;
                  setBrowserInteractEnabled((prev) => !prev);
                }}
                className={`flex items-center justify-between gap-2 rounded-[var(--r-sm,7px)] border px-2.5 py-2 text-left transition-colors disabled:cursor-not-allowed disabled:opacity-45 ${
                  effectiveBrowserInteract
                    ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] font-semibold text-foreground"
                    : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] text-muted-foreground hover:text-foreground"
                }`}
              >
                <span>페이지 조작 (매번 확인)</span>
                <span className="text-[10.5px]">{effectiveBrowserInteract ? "켜짐" : "꺼짐"}</span>
              </button>
            </div>
            {originTemplateId ? (
              <p className="text-[10.5px] text-muted-foreground">
                템플릿·가져오기 봇은 추가 권한 없이 생성되며 만든 뒤 설정에서 켤 수 있습니다.
              </p>
            ) : null}
          </div>

          <details
            open={advancedOpen || duplicateSlugError}
            onToggle={(e) => setAdvancedOpen(e.currentTarget.open)}
            className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
          >
            <summary className="cursor-pointer text-[11px] font-semibold text-muted-foreground">
              고급 설정
            </summary>
            <div className="mt-3 flex flex-col gap-3">
              <label className="flex flex-col gap-1">
                <span className="font-semibold text-muted-foreground">Slug</span>
                <input
                  type="text"
                  aria-label="Bot slug"
                  value={effectiveSlug}
                  onChange={(e) => {
                    setSlugTouched(true);
                    setSlug(e.target.value);
                  }}
                  placeholder="research-ops"
                  className={`${AF_INPUT_CLASS} font-mono`}
                />
              </label>

              <div className="grid grid-cols-3 gap-2">
                <label className="flex flex-col gap-1">
                  <span className="font-semibold text-muted-foreground">Kind</span>
                  <select
                    aria-label="Bot kind"
                    value={kind}
                    onChange={(e) => setKind(e.target.value as "primary" | "specialist")}
                    className={AF_INPUT_CLASS}
                  >
                    <option value="specialist">Specialist</option>
                    <option value="primary">Primary</option>
                  </select>
                </label>

                <label className="flex flex-col gap-1">
                  <span className="font-semibold text-muted-foreground">확인 기준</span>
                  <select
                    aria-label="Initial autonomy level"
                    value={originTemplateId ? 0 : autonomyLevel}
                    disabled={Boolean(originTemplateId)}
                    onChange={(e) => setAutonomyLevel(Number(e.target.value) as 0 | 1 | 2 | 3)}
                    className={AF_INPUT_CLASS}
                  >
                    <option value={0}>매번 확인</option>
                    <option value={1}>위험할 때만 확인 (추천)</option>
                    <option value={2}>바로 실행</option>
                    <option value={3}>바로 실행 (작업 맡기기 포함)</option>
                  </select>
                </label>

                <label className="flex flex-col gap-1">
                  <span className="font-semibold text-muted-foreground">Exec Tier</span>
                  <select
                    aria-label="Execution tier"
                    value={execTier}
                    onChange={(e) => setExecTier(Number(e.target.value) as 1 | 2)}
                    className={AF_INPUT_CLASS}
                  >
                    <option value={1}>Tier 1</option>
                    <option value={2}>Tier 2</option>
                  </select>
                </label>
              </div>

              <label className="flex flex-col gap-1">
                <span className="font-semibold text-muted-foreground">선호 모델 (선택)</span>
                <input
                  type="text"
                  aria-label="Preferred model"
                  value={preferredModel}
                  onChange={(e) => setPreferredModel(e.target.value)}
                  placeholder="예: claude-sonnet-4-5"
                  className={AF_INPUT_CLASS}
                />
              </label>

              <label className="flex flex-col gap-1">
                <span className="font-semibold text-muted-foreground">지침 문서 (선택)</span>
                <textarea
                  aria-label="Bot instructions"
                  rows={3}
                  value={instructionsMd}
                  onChange={(e) => setInstructionsMd(e.target.value)}
                  placeholder="봇의 역할, 주의할 점, 출력 형식을 적어주세요."
                  className={`${AF_INPUT_CLASS} block min-h-[84px] w-full resize-y leading-relaxed`}
                />
              </label>
            </div>
          </details>

          <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
            <div className="flex items-center gap-2">
              {onOpenTemplates ? (
                <button
                  type="button"
                  data-testid="create-bot-from-templates-btn"
                  onClick={onOpenTemplates}
                  className={AF_BTN_SECONDARY}
                >
                  템플릿에서
                </button>
              ) : null}
              <span className="text-[10.5px] text-muted-foreground">
                바깥에 남기는 동작마다 물어보는 상태로 만들어집니다
              </span>
            </div>
            <div className="flex items-center gap-2">
              <button type="button" onClick={onCancel} className={AF_BTN_SECONDARY}>
                취소
              </button>
              <button
                type="submit"
                aria-label="Create Bot"
                disabled={!canSubmit}
                className={AF_BTN_ACTION}
              >
                {busy ? "만드는 중..." : "만들기"}
              </button>
            </div>
          </div>
        </form>
      </div>
    </div>
  );
}

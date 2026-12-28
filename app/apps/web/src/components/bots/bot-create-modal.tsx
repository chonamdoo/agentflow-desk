import {
  BOT_BROWSER_INTERACT_CAPABILITY,
  BOT_BROWSER_READ_CAPABILITY,
  type BotCreateOptions,
  type BotExecHost,
  type BringItOverSource,
} from "@codeden/contracts";
import type { ScenarioPackV1 } from "@codeden/contracts/bots";
import { type FormEvent, useEffect, useState } from "react";
import { Button } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { BotAvatarPicker } from "./bot-avatar-picker";
import { BotCharacter } from "./bot-character";
import { BotCreateSelectors } from "./bot-create-selectors";
import { generateSlugSalt, resolveAutoSlug } from "./bot-create-slug";
import { AF_INPUT_CLASS, ToneBadge, toneSurfaceStyle } from "./bot-design-tokens";
import { BotImportBanner } from "./bot-import-banner";
import { resolveLocalizedPackCopy } from "./bot-pack-copy";
import { sanitizeBotSummaryDisplay } from "./bot-summary-format";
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
  readonly packs?: readonly ScenarioPackV1[];
  readonly installingPackId?: string | null;
  readonly onPreviewPack?: (pack: ScenarioPackV1) => void;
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
    description: "전용 폴더의 파일을 수정합니다. 프로젝트 저장소 안에서는 읽기 전용입니다",
  },
];

export function BotCreateModal({
  open,
  busy = false,
  error = null,
  initialHosts,
  initialAgents,
  initialImportCandidates,
  initialDraft = null,
  packs = [],
  installingPackId = null,
  onPreviewPack,
  onOpenTemplates,
  onSubmit,
  onCancel,
}: BotCreateModalProps) {
  const { lang } = useI18n();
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
  const [avatarSeed, setAvatarSeed] = useState("preset:1");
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
    } catch (err) {
      setNlSuggestedPermission(null);
      setNlSuggestedTools([]);
      setNlHint(err instanceof Error ? err.message : "초안 제안을 불러오지 못했습니다.");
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
      avatarSeed,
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

  const featuredPacks = packs.slice(0, 3);

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-[var(--s4u)] backdrop-blur-xs">
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Create Bot"
        data-testid="bot-create-modal"
        className="flex max-h-[90dvh] w-full max-w-[var(--sz-composer-max-width)] flex-col gap-[var(--s4u)] overflow-y-auto rounded-[var(--r-xl)] border border-line-2 bg-popover p-[var(--s5u)] pb-[var(--s7u)] text-fg shadow-[var(--lift-3)] scroll-pb-[var(--s7u)] scroll-thin"
      >
        <div className="flex items-center justify-between gap-[var(--s2u)]">
          <div className="flex items-center gap-[var(--s2_5u)]">
            <BotCharacter seed={avatarSeed} state="IDLE" size={36} ground="var(--popover)" />
            <h2 className="text-[length:var(--t-title)] font-semibold tracking-tight">봇 만들기</h2>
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
            style={toneSurfaceStyle()}
            className="rounded-[var(--r-md)] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-2xs)] text-failed"
          >
            {error}
          </div>
        ) : null}

        <div className="flex flex-col gap-[var(--s2u)] border-t border-line pt-[var(--s3u)] text-[length:var(--t-2xs)]">
          <span className="font-semibold text-fg3">무엇을 맡길까요?</span>
          <div className="flex gap-[var(--s1_5u)]">
            <input
              type="text"
              aria-label="한 문장 설명"
              value={nlSentence}
              onChange={(e) => setNlSentence(e.target.value)}
              placeholder="예: 매일 아침 열린 PR과 놓친 알림을 정리해 줘"
              className={`${AF_INPUT_CLASS} min-w-0 flex-1`}
            />
            <Button
              type="button"
              variant="outline"
              size="sm"
              data-testid="bot-nl-draft-btn"
              disabled={nlBusy || !nlSentence.trim()}
              pending={nlBusy}
              onClick={() => {
                void handleApplyNlDraft();
              }}
              className="shrink-0 max-md:min-h-[var(--sz-control-lg)]"
            >
              {nlBusy ? "채우는 중..." : "초안 채우기"}
            </Button>
          </div>
          <div className="flex flex-wrap gap-[var(--s1_5u)]">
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
                className="min-h-[var(--sz-control-sm)] rounded-[var(--r-pill)] border border-line bg-s2 px-[var(--s2_5u)] py-[var(--s1u)] text-[length:var(--t-2xs)] text-fg3 hover:border-line-2 hover:text-fg max-md:min-h-[var(--sz-control-lg)]"
              >
                {chip.label}
              </button>
            ))}
          </div>
          {nlHint ? (
            <div className="flex flex-wrap items-center gap-[var(--s2u)]">
              <p data-testid="bot-nl-hint" className="text-[length:var(--t-2xs)] text-fg3">
                {nlHint}
              </p>
              {!originTemplateId &&
              nlSuggestedPermission !== null &&
              nlSuggestedPermission !== autonomyLevel ? (
                <button
                  type="button"
                  data-testid="bot-nl-permission-chip"
                  onClick={() => setAutonomyLevel(nlSuggestedPermission)}
                  className="rounded-[var(--r-pill)] border border-action bg-s2 px-[var(--s2_5u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-medium text-fg hover:opacity-90"
                >
                  제안 권한 적용: {CREATE_AUTONOMY_BADGES[nlSuggestedPermission]}
                </button>
              ) : null}
              {nlSuggestedTools.map((tool) => (
                <span
                  key={tool}
                  className="rounded-[var(--r-pill)] border border-line px-[var(--s2u)] py-[var(--s0_5u)] font-mono text-[length:var(--t-3xs)] text-fg3"
                >
                  {tool}
                </span>
              ))}
            </div>
          ) : null}
        </div>

        {onOpenTemplates || featuredPacks.length > 0 ? (
          <div
            data-testid="create-bot-templates-section"
            className="flex flex-col gap-[var(--s2u)] border-t border-line pt-[var(--s3u)] text-[length:var(--t-2xs)]"
          >
            <div className="flex items-center justify-between gap-[var(--s2u)]">
              <span className="font-semibold text-fg3">비슷한 봇에서 시작</span>
              {onOpenTemplates ? (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid="create-bot-from-templates-btn"
                  onClick={onOpenTemplates}
                  className="max-md:min-h-[var(--sz-control-lg)]"
                >
                  봇 템플릿 모두 보기
                </Button>
              ) : null}
            </div>
            {featuredPacks.length > 0 && onPreviewPack ? (
              <ul className="flex flex-col divide-y divide-line">
                {featuredPacks.map((pack) => {
                  const localized = resolveLocalizedPackCopy(pack, lang);
                  const isLoading = installingPackId === pack.packId;
                  return (
                    <li
                      key={pack.packId}
                      className="flex min-h-[var(--sz-control-lg)] items-center gap-[var(--s2_5u)] py-[var(--s1_5u)]"
                    >
                      <BotCharacter
                        seed={`${pack.packId}:${pack.title}`}
                        state="PAUSED"
                        size={24}
                        ground="var(--popover)"
                      />
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-[length:var(--t-ui)] font-medium text-fg">
                          {localized.title}
                        </div>
                        <div className="truncate text-[length:var(--t-2xs)] text-fg3">
                          {sanitizeBotSummaryDisplay(localized.summary)}
                        </div>
                      </div>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        disabled={installingPackId !== null}
                        pending={isLoading}
                        onClick={() => onPreviewPack(pack)}
                        className="shrink-0 max-md:min-h-[var(--sz-control-lg)]"
                      >
                        {isLoading ? "준비 중…" : "살펴보기"}
                      </Button>
                    </li>
                  );
                })}
              </ul>
            ) : null}
          </div>
        ) : null}

        <form onSubmit={handleSubmit} className="flex flex-col gap-3 text-xs">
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

          <BotAvatarPicker avatarSeed={avatarSeed} setAvatarSeed={setAvatarSeed} />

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
            <span className="text-[length:var(--t-2xs)] leading-[1.4] text-muted-foreground">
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
                    <span className="text-[length:var(--t-2xs)] font-semibold text-foreground">
                      {option.title}
                    </span>
                    <span className="text-[length:var(--t-2xs)] leading-[1.4] text-muted-foreground">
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
                className="rounded-[var(--r-pill,999px)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 text-[length:var(--t-2xs)] font-medium text-muted-foreground"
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
                <span className="text-[length:var(--t-2xs)]">
                  {effectiveBrowserRead ? "켜짐" : "꺼짐"}
                </span>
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
                <span className="text-[length:var(--t-2xs)]">
                  {effectiveBrowserInteract ? "켜짐" : "꺼짐"}
                </span>
              </button>
            </div>
            {originTemplateId ? (
              <p className="text-[length:var(--t-2xs)] text-muted-foreground">
                템플릿·가져오기 봇은 추가 권한 없이 생성되며 만든 뒤 설정에서 켤 수 있습니다.
              </p>
            ) : null}
          </div>

          <details
            open={advancedOpen || duplicateSlugError}
            onToggle={(e) => setAdvancedOpen(e.currentTarget.open)}
            className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
          >
            <summary className="cursor-pointer text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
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
                  className={`${AF_INPUT_CLASS} block min-h-21 w-full resize-y leading-relaxed`}
                />
              </label>
            </div>
          </details>

          <div
            data-testid="bot-create-next-steps-hint"
            className="flex flex-col gap-[var(--s1_5u)] rounded-[var(--r-md)] border border-border bg-[var(--card)] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-2xs)]"
          >
            <span className="font-semibold text-fg">만든 뒤 한 곳에서 이어서 설정할 수 있어요</span>
            <div className="flex flex-wrap items-center gap-[var(--s1_5u)] text-fg3">
              <span className="rounded-[var(--r-pill)] border border-border px-[var(--s2u)] py-[var(--s0_5u)]">
                외부 연결 (Telegram · Slack · Gmail · 캘린더)
              </span>
              <span className="rounded-[var(--r-pill)] border border-border px-[var(--s2u)] py-[var(--s0_5u)]">
                예약 · 아침 브리핑
              </span>
              <span className="rounded-[var(--r-pill)] border border-border px-[var(--s2u)] py-[var(--s0_5u)]">
                바로 대화 시작
              </span>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)] border-t border-line pt-[var(--s3u)]">
            <span className="text-[length:var(--t-2xs)] text-fg3">
              바깥에 남기는 동작마다 물어보는 상태로 만들어져요
            </span>
            <div className="flex items-center gap-[var(--s2u)]">
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={onCancel}
                className="max-md:min-h-[var(--sz-control-lg)]"
              >
                취소
              </Button>
              <Button
                type="submit"
                variant="default"
                size="sm"
                aria-label="Create Bot"
                disabled={!canSubmit}
                pending={busy}
                className="max-md:min-h-[var(--sz-control-lg)]"
              >
                {busy ? "만드는 중..." : "만들기"}
              </Button>
            </div>
          </div>
        </form>
      </div>
    </div>
  );
}

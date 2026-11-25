import { type FormEvent, useState } from "react";
import { BotCharacter } from "./bot-character";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  ToneBadge,
  toneSurfaceStyle,
} from "./bot-design-tokens";

export interface CreateBotFormValues {
  readonly displayName: string;
  readonly slug: string;
  readonly role: string;
  readonly kind: "primary" | "specialist";
  readonly autonomyLevel: 0 | 1 | 2 | 3;
  readonly execTier: 1 | 2;
  readonly instructionsMd?: string;
}

export interface BotCreateModalProps {
  readonly open: boolean;
  readonly busy?: boolean;
  readonly error?: string | null;
  readonly onSubmit: (values: CreateBotFormValues) => void;
  readonly onCancel: () => void;
}

function generateSlugSalt(): string {
  return globalThis.crypto.randomUUID().replace(/-/g, "").slice(0, 6);
}

function toSlug(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 30);
}

function resolveAutoSlug(displayName: string, slugSalt: string): string {
  const trimmed = displayName.trim();
  if (trimmed.length === 0) return "";
  const ascii = toSlug(trimmed);
  const strippedNonAscii = /[^\x20-\x7e]/.test(trimmed);
  if (strippedNonAscii || ascii.length < 2) {
    const prefix = ascii.length > 0 ? ascii.slice(0, 23).replace(/-+$/, "") : "bot";
    return `${prefix || "bot"}-${slugSalt}`;
  }
  return ascii;
}

const CREATE_AUTONOMY_BADGES: Record<0 | 1 | 2 | 3, string> = {
  0: "항상 물어보기",
  1: "초안만 작성",
  2: "허용 범위 자동",
  3: "전부 자동 실행",
};

export function BotCreateModal({
  open,
  busy = false,
  error = null,
  onSubmit,
  onCancel,
}: BotCreateModalProps) {
  const [slugSalt] = useState(generateSlugSalt);
  const [displayName, setDisplayName] = useState("");
  const [slugTouched, setSlugTouched] = useState(false);
  const [slug, setSlug] = useState("");
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [role, setRole] = useState("");
  const [kind, setKind] = useState<"primary" | "specialist">("specialist");
  const [autonomyLevel, setAutonomyLevel] = useState<0 | 1 | 2 | 3>(1);
  const [execTier, setExecTier] = useState<1 | 2>(1);
  const [instructionsMd, setInstructionsMd] = useState("");

  if (!open) return null;

  const effectiveSlug = slugTouched ? slug : resolveAutoSlug(displayName, slugSalt);
  const duplicateSlugError = Boolean(error && /already exists|bot_already_exists|409/i.test(error));
  const canSubmit =
    !busy &&
    displayName.trim().length > 0 &&
    /^[a-z0-9][a-z0-9-]{1,30}$/.test(effectiveSlug) &&
    role.trim().length > 0;

  const handleSubmit = (event: FormEvent) => {
    event.preventDefault();
    if (!canSubmit) return;
    onSubmit({
      displayName: displayName.trim(),
      slug: effectiveSlug,
      role: role.trim(),
      kind,
      autonomyLevel,
      execTier,
      ...(instructionsMd.trim().length > 0 ? { instructionsMd: instructionsMd.trim() } : {}),
    });
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-[2px]">
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Create Bot"
        data-testid="bot-create-modal"
        className="flex w-full max-w-lg flex-col gap-3.5 rounded-[16px] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-5 text-foreground shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_22px_54px_-16px_oklch(0_0_0/68%)]"
      >
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2.5">
            <BotCharacter
              seed={displayName || effectiveSlug || "new-bot"}
              state="IDLE"
              size={28}
              ground="var(--s1, var(--card))"
            />
            <h2 className="text-[15.5px] font-semibold tracking-tight">새 봇 만들기</h2>
          </div>
          <ToneBadge tone="idle" glyph="shield">
            {CREATE_AUTONOMY_BADGES[autonomyLevel]}
          </ToneBadge>
        </div>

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

          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">하는 일</span>
            <input
              type="text"
              aria-label="Bot role"
              value={role}
              onChange={(e) => setRole(e.target.value)}
              placeholder="예: 자료를 조사하고 초안을 작성합니다"
              className={AF_INPUT_CLASS}
            />
          </label>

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
                  <span className="font-semibold text-muted-foreground">실행 권한</span>
                  <select
                    aria-label="Initial autonomy level"
                    value={autonomyLevel}
                    onChange={(e) => setAutonomyLevel(Number(e.target.value) as 0 | 1 | 2 | 3)}
                    className={AF_INPUT_CLASS}
                  >
                    <option value={0}>항상 물어보기</option>
                    <option value={1}>초안만 작성 (추천)</option>
                    <option value={2}>허용 범위 자동</option>
                    <option value={3}>전부 자동 실행</option>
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
                <span className="font-semibold text-muted-foreground">Instructions (Optional)</span>
                <textarea
                  aria-label="Bot instructions"
                  rows={3}
                  value={instructionsMd}
                  onChange={(e) => setInstructionsMd(e.target.value)}
                  placeholder="SOUL / operating instructions..."
                  className={AF_INPUT_CLASS}
                />
              </label>
            </div>
          </details>

          <div className="flex items-center justify-end gap-2 pt-1">
            <button type="button" onClick={onCancel} className={AF_BTN_SECONDARY}>
              취소
            </button>
            <button
              type="submit"
              aria-label="Create Bot"
              disabled={!canSubmit}
              className={AF_BTN_ACTION}
            >
              {busy ? "만드는 중..." : "봇 만들기"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

import { type FormEvent, useState } from "react";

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

function toSlug(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 30);
}

export function BotCreateModal({
  open,
  busy = false,
  error = null,
  onSubmit,
  onCancel,
}: BotCreateModalProps) {
  const [displayName, setDisplayName] = useState("");
  const [slugTouched, setSlugTouched] = useState(false);
  const [slug, setSlug] = useState("");
  const [role, setRole] = useState("");
  const [kind, setKind] = useState<"primary" | "specialist">("specialist");
  const [autonomyLevel, setAutonomyLevel] = useState<0 | 1 | 2 | 3>(0);
  const [execTier, setExecTier] = useState<1 | 2>(1);
  const [instructionsMd, setInstructionsMd] = useState("");

  if (!open) return null;

  const effectiveSlug = slugTouched ? slug : toSlug(displayName);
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
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4">
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Create Bot"
        data-testid="bot-create-modal"
        className="flex w-full max-w-lg flex-col gap-3 rounded-xl border border-border bg-card p-5 text-foreground shadow-lg"
      >
        <div className="flex items-center justify-between">
          <h2 className="text-base font-semibold">New Bot</h2>
          <span className="rounded-full border border-border bg-surface px-2 py-0.5 font-mono text-[11px] text-muted-foreground">
            Default L0 Safe Start
          </span>
        </div>

        {error ? (
          <div
            role="alert"
            data-testid="bot-create-error"
            className="rounded-lg border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
          >
            {error}
          </div>
        ) : null}

        <form onSubmit={handleSubmit} className="flex flex-col gap-3 text-xs">
          <label className="flex flex-col gap-1">
            <span className="font-medium text-muted-foreground">Display Name</span>
            <input
              type="text"
              aria-label="Bot display name"
              value={displayName}
              onChange={(e) => setDisplayName(e.target.value)}
              placeholder="Research Ops"
              className="rounded-md border border-input bg-surface px-2.5 py-1.5 text-foreground"
            />
          </label>

          <label className="flex flex-col gap-1">
            <span className="font-medium text-muted-foreground">Slug</span>
            <input
              type="text"
              aria-label="Bot slug"
              value={effectiveSlug}
              onChange={(e) => {
                setSlugTouched(true);
                setSlug(e.target.value);
              }}
              placeholder="research-ops"
              className="rounded-md border border-input bg-surface px-2.5 py-1.5 font-mono text-foreground"
            />
          </label>

          <label className="flex flex-col gap-1">
            <span className="font-medium text-muted-foreground">Role</span>
            <input
              type="text"
              aria-label="Bot role"
              value={role}
              onChange={(e) => setRole(e.target.value)}
              placeholder="Monitors feeds and prepares grounded briefs"
              className="rounded-md border border-input bg-surface px-2.5 py-1.5 text-foreground"
            />
          </label>

          <div className="grid grid-cols-3 gap-2">
            <label className="flex flex-col gap-1">
              <span className="font-medium text-muted-foreground">Kind</span>
              <select
                aria-label="Bot kind"
                value={kind}
                onChange={(e) => setKind(e.target.value as "primary" | "specialist")}
                className="rounded-md border border-input bg-surface px-2 py-1.5 text-foreground"
              >
                <option value="specialist">Specialist</option>
                <option value="primary">Primary</option>
              </select>
            </label>

            <label className="flex flex-col gap-1">
              <span className="font-medium text-muted-foreground">Autonomy</span>
              <select
                aria-label="Initial autonomy level"
                value={autonomyLevel}
                onChange={(e) => setAutonomyLevel(Number(e.target.value) as 0 | 1 | 2 | 3)}
                className="rounded-md border border-input bg-surface px-2 py-1.5 text-foreground"
              >
                <option value={0}>L0 Ask</option>
                <option value={1}>L1 Draft</option>
                <option value={2}>L2 Bounded</option>
                <option value={3}>L3 Delegated</option>
              </select>
            </label>

            <label className="flex flex-col gap-1">
              <span className="font-medium text-muted-foreground">Exec Tier</span>
              <select
                aria-label="Execution tier"
                value={execTier}
                onChange={(e) => setExecTier(Number(e.target.value) as 1 | 2)}
                className="rounded-md border border-input bg-surface px-2 py-1.5 text-foreground"
              >
                <option value={1}>Tier 1</option>
                <option value={2}>Tier 2</option>
              </select>
            </label>
          </div>

          <label className="flex flex-col gap-1">
            <span className="font-medium text-muted-foreground">Instructions (Optional)</span>
            <textarea
              aria-label="Bot instructions"
              rows={3}
              value={instructionsMd}
              onChange={(e) => setInstructionsMd(e.target.value)}
              placeholder="SOUL / operating instructions..."
              className="rounded-md border border-input bg-surface px-2.5 py-1.5 text-foreground"
            />
          </label>

          <div className="flex items-center justify-end gap-2 pt-1">
            <button
              type="button"
              onClick={onCancel}
              className="rounded-md border border-border bg-surface px-3 py-1.5 font-medium text-foreground hover:bg-accent"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={!canSubmit}
              className="rounded-md border border-primary bg-primary px-3 py-1.5 font-medium text-primary-foreground hover:bg-primary/90 disabled:opacity-50"
            >
              {busy ? "Creating..." : "Create Bot"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

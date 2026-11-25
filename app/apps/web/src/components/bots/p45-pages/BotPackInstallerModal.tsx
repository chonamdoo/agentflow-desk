import type { PackInstallPreview } from "@codeden/contracts/bots";
import { useState } from "react";

export interface BotPackInstallerModalProps {
  preview: PackInstallPreview;
  onConfirmInstall: (intentId: string) => void;
  onCancel: () => void;
}

function buildKeyedMessages(
  prefix: string,
  items: readonly string[],
): Array<{ key: string; text: string }> {
  const counts = new Map<string, number>();
  return items.map((text) => {
    const occ = (counts.get(text) ?? 0) + 1;
    counts.set(text, occ);
    return { key: `${prefix}:${occ}:${text}`, text };
  });
}

export function BotPackInstallerModal({
  preview,
  onConfirmInstall,
  onCancel,
}: BotPackInstallerModalProps) {
  const previewKey = `${preview.intentId}:${preview.previewSha256}`;
  const [confirmedPreviewKey, setConfirmedPreviewKey] = useState<string | null>(null);
  const ownerConfirmed = confirmedPreviewKey === previewKey;
  const hasBlockers = preview.blockers.length > 0;
  const canConfirm = ownerConfirmed && !hasBlockers;
  const keyedWarnings = buildKeyedMessages("warn", preview.lossReport.warnings);
  const keyedBlockers = buildKeyedMessages("blocker", preview.blockers);

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4">
      <div
        role="dialog"
        aria-modal="true"
        aria-label={`Install ${preview.packName}`}
        data-testid="bot-pack-installer-modal"
        className="flex max-h-[85vh] w-full max-w-xl flex-col gap-3 overflow-y-auto rounded-xl border border-border bg-card p-5 text-foreground shadow-lg"
      >
        <div className="flex items-center justify-between gap-2">
          <h2 className="text-base font-semibold">Install Pack: {preview.packName}</h2>
          <span className="rounded-full border border-status-waiting/35 bg-status-waiting/15 px-2.5 py-0.5 text-[11px] font-semibold text-status-waiting">
            Safe Import · L{preview.targetAutonomyLevel}
          </span>
        </div>

        <dl className="grid grid-cols-2 gap-x-4 gap-y-1.5 rounded-lg border border-border bg-surface p-3 text-xs">
          <dt className="text-muted-foreground">Format</dt>
          <dd className="font-mono">{preview.sourceFormat}</dd>
          <dt className="text-muted-foreground">Bundle SHA-256</dt>
          <dd data-testid="pack-bundle-sha" className="truncate font-mono">
            {preview.bundleSha256}
          </dd>
          <dt className="text-muted-foreground">Preview SHA-256</dt>
          <dd data-testid="pack-preview-sha" className="truncate font-mono">
            {preview.previewSha256}
          </dd>
          <dt className="text-muted-foreground">Autonomy Level</dt>
          <dd className="font-semibold">L{preview.targetAutonomyLevel}</dd>
          <dt className="text-muted-foreground">Routines</dt>
          <dd>{preview.routinesPaused ? "Paused" : "Active"}</dd>
          <dt className="text-muted-foreground">Scripts</dt>
          <dd>{preview.scriptsInert ? "Inert" : "Executable"}</dd>
          <dt className="text-muted-foreground">Enabled Capabilities</dt>
          <dd>{preview.enabledCapabilities.length}</dd>
          <dt className="text-muted-foreground">Skills Count</dt>
          <dd>{preview.skillsCount}</dd>
        </dl>

        {preview.lossReport.droppedMultiAgentTopology ? (
          <div
            role="alert"
            data-testid="loss-report-topology"
            className="rounded-lg border border-status-waiting/40 bg-status-waiting/10 px-3 py-2 text-xs text-status-waiting"
          >
            Multi-agent room topology cannot be auto-activated and will be split for manual review.
          </div>
        ) : null}

        {keyedWarnings.length > 0 ? (
          <ul
            data-testid="loss-report-warnings"
            className="flex flex-col gap-1 rounded-lg border border-border bg-muted/40 px-3 py-2 text-xs text-muted-foreground"
          >
            {keyedWarnings.map((item) => (
              <li key={item.key}>{item.text}</li>
            ))}
          </ul>
        ) : null}

        {hasBlockers ? (
          <ul
            role="alert"
            data-testid="install-blockers"
            className="flex flex-col gap-1 rounded-lg border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
          >
            {keyedBlockers.map((item) => (
              <li key={item.key}>{item.text}</li>
            ))}
          </ul>
        ) : null}

        <label className="flex cursor-pointer items-center gap-2 text-xs">
          <input
            type="checkbox"
            checked={ownerConfirmed}
            disabled={hasBlockers}
            onChange={(e) => setConfirmedPreviewKey(e.target.checked ? previewKey : null)}
          />
          <span>Install at L0 with paused routines and inert scripts</span>
        </label>

        <div className="flex items-center justify-end gap-2 pt-1">
          <button
            type="button"
            onClick={onCancel}
            className="rounded-md border border-border bg-surface px-3 py-1.5 text-xs font-medium text-foreground transition-colors hover:bg-accent"
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={!canConfirm}
            onClick={() => onConfirmInstall(preview.intentId)}
            className="rounded-md border border-primary bg-primary px-3 py-1.5 text-xs font-medium text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
          >
            Confirm L0 Install
          </button>
        </div>
      </div>
    </div>
  );
}

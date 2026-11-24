import { useState } from "react";
import type { PackInstallPreview } from "../../../../../../packages/contracts/src/p45-pages";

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
    <div
      role="dialog"
      aria-modal="true"
      aria-label={`Install ${preview.packName}`}
      data-testid="bot-pack-installer-modal"
    >
      <h2>Install Pack: {preview.packName}</h2>
      <dl>
        <dt>Format</dt>
        <dd>{preview.sourceFormat}</dd>
        <dt>Bundle SHA-256</dt>
        <dd data-testid="pack-bundle-sha">{preview.bundleSha256}</dd>
        <dt>Preview SHA-256</dt>
        <dd data-testid="pack-preview-sha">{preview.previewSha256}</dd>
        <dt>Autonomy Level</dt>
        <dd>L{preview.targetAutonomyLevel}</dd>
        <dt>Routines</dt>
        <dd>{preview.routinesPaused ? "Paused" : "Active"}</dd>
        <dt>Scripts</dt>
        <dd>{preview.scriptsInert ? "Inert" : "Executable"}</dd>
        <dt>Enabled Capabilities</dt>
        <dd>{preview.enabledCapabilities.length}</dd>
        <dt>Skills Count</dt>
        <dd>{preview.skillsCount}</dd>
      </dl>

      {preview.lossReport.droppedMultiAgentTopology ? (
        <div role="alert" data-testid="loss-report-topology">
          Multi-agent room topology cannot be auto-activated and will be split for manual review.
        </div>
      ) : null}

      {keyedWarnings.length > 0 ? (
        <ul data-testid="loss-report-warnings">
          {keyedWarnings.map((item) => (
            <li key={item.key}>{item.text}</li>
          ))}
        </ul>
      ) : null}

      {hasBlockers ? (
        <ul role="alert" data-testid="install-blockers">
          {keyedBlockers.map((item) => (
            <li key={item.key}>{item.text}</li>
          ))}
        </ul>
      ) : null}

      <label>
        <input
          type="checkbox"
          checked={ownerConfirmed}
          disabled={hasBlockers}
          onChange={(e) => setConfirmedPreviewKey(e.target.checked ? previewKey : null)}
        />
        Install at L0 with paused routines and inert scripts
      </label>

      <div>
        <button type="button" onClick={onCancel}>
          Cancel
        </button>
        <button
          type="button"
          disabled={!canConfirm}
          onClick={() => onConfirmInstall(preview.intentId)}
        >
          Confirm L0 Install
        </button>
      </div>
    </div>
  );
}

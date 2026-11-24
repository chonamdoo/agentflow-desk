import { useState } from "react";
import type { PackInstallPreview } from "../../../../../../packages/contracts/src/p45-pages";

export interface BotPackInstallerModalProps {
  preview: PackInstallPreview;
  onConfirmInstall: (intentId: string) => void;
  onCancel: () => void;
}

export function BotPackInstallerModal({
  preview,
  onConfirmInstall,
  onCancel,
}: BotPackInstallerModalProps) {
  const [ownerConfirmed, setOwnerConfirmed] = useState(false);
  const hasBlockers = preview.blockers.length > 0;
  const canConfirm = ownerConfirmed && !hasBlockers;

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

      {preview.lossReport.warnings.length > 0 ? (
        <ul data-testid="loss-report-warnings">
          {preview.lossReport.warnings.map((w) => (
            <li key={`warn:${w}`}>{w}</li>
          ))}
        </ul>
      ) : null}

      {hasBlockers ? (
        <ul role="alert" data-testid="install-blockers">
          {preview.blockers.map((b) => (
            <li key={`blocker:${b}`}>{b}</li>
          ))}
        </ul>
      ) : null}

      <label>
        <input
          type="checkbox"
          checked={ownerConfirmed}
          disabled={hasBlockers}
          onChange={(e) => setOwnerConfirmed(e.target.checked)}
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

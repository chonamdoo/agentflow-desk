import type { PackInstallPreview } from "@codeden/contracts/bots";
import { useState } from "react";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  StatusGlyph,
  TONE_VARS,
  ToneBadge,
  toneSurfaceStyle,
} from "../bot-design-tokens";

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
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-[2px]">
      <div
        role="dialog"
        aria-modal="true"
        aria-label={`Install ${preview.packName}`}
        data-testid="bot-pack-installer-modal"
        className="flex max-h-[85vh] w-full max-w-xl flex-col gap-3.5 overflow-y-auto rounded-[16px] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-5 text-foreground shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_22px_54px_-16px_oklch(0_0_0/68%)]"
      >
        <div className="flex items-center justify-between gap-2">
          <h2 className="text-[15.5px] font-semibold tracking-tight">{preview.packName} 추가</h2>
          <ToneBadge tone="needs" glyph="shield">
            안전 모드
          </ToneBadge>
        </div>

        <p className="text-xs leading-[1.55] text-muted-foreground">
          안전 모드로 추가됩니다. 실행 전 항상 확인하며 예약 작업은 일시정지 상태로 시작합니다.
        </p>

        <details
          data-diagnostics-drawer="true"
          className="rounded-[12px] bg-[var(--s2,var(--secondary))] p-3"
        >
          <summary className="flex cursor-pointer items-center gap-1.5 text-[11px] font-semibold text-foreground/85">
            <StatusGlyph kind="shield" className="size-3.5" />
            <span>상세 검증 정보 보기</span>
          </summary>
          <div className="mt-2.5">
            <p className="mb-2 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
              AgentFlow 검증 매니페스트
            </p>
            <dl className="grid grid-cols-2 gap-x-4 gap-y-1.5 text-[11px]">
              <dt className="font-semibold text-muted-foreground">Format</dt>
              <dd className="font-mono text-foreground">{preview.sourceFormat}</dd>
              <dt className="font-semibold text-muted-foreground">Bundle SHA-256</dt>
              <dd data-testid="pack-bundle-sha" className="truncate font-mono text-foreground">
                {preview.bundleSha256}
              </dd>
              <dt className="font-semibold text-muted-foreground">Preview SHA-256</dt>
              <dd data-testid="pack-preview-sha" className="truncate font-mono text-foreground">
                {preview.previewSha256}
              </dd>
              <dt className="font-semibold text-muted-foreground">Autonomy Level</dt>
              <dd className="font-mono font-semibold text-foreground">
                L{preview.targetAutonomyLevel}
              </dd>
              <dt className="font-semibold text-muted-foreground">Routines</dt>
              <dd className="font-mono text-foreground">
                {preview.routinesPaused ? "Paused" : "Active"}
              </dd>
              <dt className="font-semibold text-muted-foreground">Scripts</dt>
              <dd className="font-mono text-foreground">
                {preview.scriptsInert ? "Inert" : "Executable"}
              </dd>
              <dt className="font-semibold text-muted-foreground">Enabled Capabilities</dt>
              <dd className="font-mono text-foreground">{preview.enabledCapabilities.length}</dd>
              <dt className="font-semibold text-muted-foreground">Skills Count</dt>
              <dd className="font-mono text-foreground">{preview.skillsCount}</dd>
            </dl>
          </div>
        </details>

        {preview.lossReport.droppedMultiAgentTopology ? (
          <div
            role="alert"
            data-testid="loss-report-topology"
            style={toneSurfaceStyle("needs")}
            className="rounded-[12px] px-3 py-2 text-xs font-medium"
          >
            <span style={{ color: TONE_VARS.needs }}>
              Multi-agent room topology cannot be auto-activated and will be split for manual
              review.
            </span>
          </div>
        ) : null}

        {keyedWarnings.length > 0 ? (
          <ul
            data-testid="loss-report-warnings"
            className="flex flex-col gap-1 rounded-[12px] border border-dashed border-foreground/20 bg-foreground/[0.04] px-3 py-2 font-mono text-[11px] text-muted-foreground"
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
            style={toneSurfaceStyle("failed")}
            className="flex flex-col gap-1 rounded-[12px] px-3 py-2 font-mono text-[11px]"
          >
            {keyedBlockers.map((item) => (
              <li key={item.key} style={{ color: TONE_VARS.failed }}>
                {item.text}
              </li>
            ))}
          </ul>
        ) : null}

        <label className="flex cursor-pointer items-center gap-2 rounded-[9px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2 text-xs">
          <input
            type="checkbox"
            checked={ownerConfirmed}
            disabled={hasBlockers}
            onChange={(e) => setConfirmedPreviewKey(e.target.checked ? previewKey : null)}
          />
          <span>실행 전 항상 확인하고 예약 작업은 일시정지 상태로 추가합니다</span>
        </label>

        <div className="flex items-center justify-end gap-2 pt-1">
          <button type="button" onClick={onCancel} className={AF_BTN_SECONDARY}>
            취소
          </button>
          <button
            type="button"
            aria-label="Confirm L0 Install"
            disabled={!canConfirm}
            onClick={() => onConfirmInstall(preview.intentId)}
            className={AF_BTN_ACTION}
          >
            안전 모드로 추가
          </button>
        </div>
      </div>
    </div>
  );
}

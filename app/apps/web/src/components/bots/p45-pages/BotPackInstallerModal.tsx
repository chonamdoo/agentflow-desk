import type { PackInstallPreview } from "@codeden/contracts/bots";
import { useState } from "react";
import { useI18n } from "@/lib/i18n";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  StatusGlyph,
  TONE_VARS,
  ToneBadge,
  toneSurfaceStyle,
} from "../bot-design-tokens";
import { resolveLocalizedPackCopy } from "../bot-pack-copy";
import { sanitizeBotSummaryDisplay } from "../bot-summary-format";

export interface BotPackInstallerModalProps {
  preview: PackInstallPreview;
  displayPackName?: string;
  packSummary?: string;
  isBuiltinCatalog?: boolean;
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
  displayPackName,
  packSummary,
  isBuiltinCatalog = false,
  onConfirmInstall,
  onCancel,
}: BotPackInstallerModalProps) {
  const { lang, t } = useI18n();
  const fallbackCopy = resolveLocalizedPackCopy(
    {
      title: preview.packName,
      allowTitleAliasFallback: isBuiltinCatalog === true,
    },
    lang,
  );
  const resolvedPackName =
    displayPackName?.trim() || (fallbackCopy.packId ? fallbackCopy.title : preview.packName);
  const rawPackSummary = packSummary?.trim() || (fallbackCopy.packId ? fallbackCopy.summary : "");
  const resolvedPackSummary = rawPackSummary ? sanitizeBotSummaryDisplay(rawPackSummary) : "";
  const previewKey = `${preview.intentId}:${preview.previewSha256}`;
  const [confirmedPreviewKey, setConfirmedPreviewKey] = useState<string | null>(null);
  const [showFullHashes, setShowFullHashes] = useState(false);
  const [copiedHashKey, setCopiedHashKey] = useState<"bundle" | "preview" | null>(null);
  const ownerConfirmed = confirmedPreviewKey === previewKey;
  const hasBlockers = preview.blockers.length > 0;
  const canConfirm = ownerConfirmed && !hasBlockers;
  const keyedWarnings = buildKeyedMessages("warn", preview.lossReport.warnings);
  const keyedBlockers = buildKeyedMessages("blocker", preview.blockers);

  const handleCopyHash = (key: "bundle" | "preview", value: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(value).catch(() => {
        setCopiedHashKey(null);
      });
    }
    setCopiedHashKey(key);
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-[2px]">
      <div
        role="dialog"
        aria-modal="true"
        aria-label={`Install ${resolvedPackName}`}
        data-testid="bot-pack-installer-modal"
        className="flex max-h-[88dvh] w-full max-w-[640px] flex-col gap-[var(--s3_5u)] overflow-y-auto rounded-[var(--r-xl)] border border-[var(--line-2)] bg-[var(--s1)] p-[var(--s5u)] pb-[var(--s7u)] text-foreground shadow-[var(--lift-3)] scroll-pb-[var(--s7u)] scroll-thin"
      >
        <div className="flex items-center justify-between gap-2">
          <h2 className="break-keep text-[length:var(--t-title)] font-semibold tracking-tight">
            {t("bots.gallery.installTitle", { name: resolvedPackName })}
          </h2>
          <ToneBadge tone="needs" glyph="shield">
            안전 모드
          </ToneBadge>
        </div>

        {resolvedPackSummary ? (
          <div
            data-testid="pack-installer-summary"
            className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-3 py-2.5"
          >
            <p className="mb-1 text-[length:var(--t-2xs)] font-bold tracking-[0.08em] text-muted-foreground uppercase">
              {t("bots.gallery.packDescriptionLabel")}
            </p>
            <p className="break-keep text-xs leading-[1.55] text-foreground/90">
              {resolvedPackSummary}
            </p>
          </div>
        ) : null}

        <p className="break-keep text-xs leading-[1.55] text-muted-foreground">
          {t("bots.gallery.installSafeModeNote")}
        </p>

        <details
          data-diagnostics-drawer="true"
          className="rounded-[var(--r-md)] bg-[var(--s2)] p-3"
        >
          <summary className="flex cursor-pointer items-center gap-1.5 text-[length:var(--t-2xs)] font-semibold text-foreground/85">
            <StatusGlyph kind="shield" className="size-3.5" />
            <span>상세 검증 정보 보기</span>
          </summary>
          <div className="mt-2.5 flex flex-col gap-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                Nara 검증 매니페스트
              </p>
              <button
                type="button"
                data-testid="pack-hash-expand-toggle"
                onClick={() => setShowFullHashes((prev) => !prev)}
                className={`${AF_BTN_SECONDARY} px-2 py-0.5 text-[length:var(--t-2xs)]`}
              >
                {showFullHashes ? "해시 접기" : "해시 전체 보기"}
              </button>
            </div>
            <div className="overflow-x-auto">
              <dl className="kv text-[length:var(--t-2xs)]">
                <dt className="font-semibold text-muted-foreground">Format</dt>
                <dd className="font-mono text-foreground">{preview.sourceFormat}</dd>
                <dt className="font-semibold text-muted-foreground">Bundle SHA-256</dt>
                <dd className="flex items-start justify-between gap-2 font-mono text-foreground">
                  <span
                    data-testid="pack-bundle-sha"
                    className={showFullHashes ? "break-all" : "truncate"}
                  >
                    {preview.bundleSha256}
                  </span>
                  <button
                    type="button"
                    aria-label="Bundle SHA-256 복사"
                    onClick={() => handleCopyHash("bundle", preview.bundleSha256)}
                    className="shrink-0 rounded-[var(--r-sm)] border border-[var(--line)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-muted-foreground hover:text-foreground"
                  >
                    {copiedHashKey === "bundle" ? "복사됨" : "복사"}
                  </button>
                </dd>
                <dt className="font-semibold text-muted-foreground">Preview SHA-256</dt>
                <dd className="flex items-start justify-between gap-2 font-mono text-foreground">
                  <span
                    data-testid="pack-preview-sha"
                    className={showFullHashes ? "break-all" : "truncate"}
                  >
                    {preview.previewSha256}
                  </span>
                  <button
                    type="button"
                    aria-label="Preview SHA-256 복사"
                    onClick={() => handleCopyHash("preview", preview.previewSha256)}
                    className="shrink-0 rounded-[var(--r-sm)] border border-[var(--line)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-muted-foreground hover:text-foreground"
                  >
                    {copiedHashKey === "preview" ? "복사됨" : "복사"}
                  </button>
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
                  {preview.scriptsInert ? "비활성" : "실행 가능"}
                </dd>
                <dt className="font-semibold text-muted-foreground">Enabled Capabilities</dt>
                <dd className="font-mono text-foreground">{preview.enabledCapabilities.length}</dd>
                <dt className="font-semibold text-muted-foreground">Skills Count</dt>
                <dd className="font-mono text-foreground">{preview.skillsCount}</dd>
              </dl>
            </div>
          </div>
        </details>

        {preview.lossReport.droppedMultiAgentTopology ? (
          <div
            role="alert"
            data-testid="loss-report-topology"
            style={toneSurfaceStyle("needs")}
            className="rounded-[var(--r-md)] px-3 py-2 text-xs font-medium"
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
            className="flex flex-col gap-1 rounded-[var(--r-md)] border border-dashed border-foreground/20 bg-foreground/[0.04] px-3 py-2 font-mono text-[length:var(--t-2xs)] text-muted-foreground"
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
            className="flex flex-col gap-1 rounded-[var(--r-md)] px-3 py-2 font-mono text-[length:var(--t-2xs)]"
          >
            {keyedBlockers.map((item) => (
              <li key={item.key} style={{ color: TONE_VARS.failed }}>
                {item.text}
              </li>
            ))}
          </ul>
        ) : null}

        <p className="text-[length:var(--t-2xs)] text-muted-foreground">
          권한·루틴·스크립트·외부 연동이 모두 <strong>꺼진 채로</strong> 들어옵니다. 설치가 곧
          실행이 되지 않습니다.
        </p>

        <label className="flex cursor-pointer items-center gap-2 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-3 py-2 text-xs">
          <input
            type="checkbox"
            checked={ownerConfirmed}
            disabled={hasBlockers}
            onChange={(e) => setConfirmedPreviewKey(e.target.checked ? previewKey : null)}
          />
          <span>실행 전 항상 확인하고 예약 작업은 멈춤 상태로 추가합니다</span>
        </label>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
          <span className="text-[length:var(--t-2xs)] text-muted-foreground">
            {!ownerConfirmed && !hasBlockers
              ? "위 상자를 체크해야 추가할 수 있습니다."
              : hasBlockers
                ? "차단 항목을 먼저 해결해야 합니다."
                : ""}
          </span>
          <div className="flex items-center gap-2">
            <button type="button" onClick={onCancel} className={AF_BTN_SECONDARY}>
              취소
            </button>
            <button
              type="button"
              aria-label="안전 모드로 추가"
              disabled={!canConfirm}
              onClick={() => onConfirmInstall(preview.intentId)}
              className={AF_BTN_ACTION}
            >
              안전 모드로 추가
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

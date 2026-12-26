import { useId, useState } from "react";
import { Button, Input } from "@/components/ui/design-system";
import { Switch } from "@/components/ui/switch";
import {
  COMPACTION_SETTINGS_ANCHOR,
  COMPACTION_THRESHOLD_MAX,
  COMPACTION_THRESHOLD_MIN,
  IDLE_COMPACTION_MAX_PERCENT,
  IDLE_COMPACTION_MIN_PERCENT,
  parseCompactionPercent,
} from "@/lib/compact-session";
import { useI18n } from "@/lib/i18n";
import { SettingRow, useSettings } from "./settings-ui";

function usePercentDraft(value: number, min: number, max: number) {
  const base = String(value);
  const [state, setState] = useState({ base, value: base });
  const draft = state.base === base ? state.value : base;
  return {
    draft,
    parsed: parseCompactionPercent(draft, min, max),
    setDraft: (next: string) => setState({ base, value: next }),
  };
}

export function CompactionSettings() {
  const { settings, update, isPending } = useSettings();
  const { t } = useI18n();
  const thresholdErrorId = useId();
  const idleMinErrorId = useId();
  const { autoCompactThresholdPercent, idleCompactEnabled, idleCompactMinUsedPercent } =
    settings.compaction;
  const threshold = usePercentDraft(
    autoCompactThresholdPercent ?? 50,
    COMPACTION_THRESHOLD_MIN,
    COMPACTION_THRESHOLD_MAX,
  );
  const idleMin = usePercentDraft(
    idleCompactMinUsedPercent ?? 50,
    IDLE_COMPACTION_MIN_PERCENT,
    IDLE_COMPACTION_MAX_PERCENT,
  );
  const thresholdError =
    threshold.parsed === null
      ? t("settings.compaction.rangeError", {
          min: COMPACTION_THRESHOLD_MIN,
          max: COMPACTION_THRESHOLD_MAX,
        })
      : null;
  const idleMinError =
    idleMin.parsed === null
      ? t("settings.compaction.rangeError", {
          min: IDLE_COMPACTION_MIN_PERCENT,
          max: IDLE_COMPACTION_MAX_PERCENT,
        })
      : null;
  return (
    <div id={COMPACTION_SETTINGS_ANCHOR} className="divide-y divide-[var(--line,var(--border))]">
      <div data-testid="global-compaction-setting">
        <SettingRow
          label={t("settings.compaction.threshold")}
          help={
            autoCompactThresholdPercent !== null
              ? t("settings.compaction.thresholdHelp", { percent: autoCompactThresholdPercent })
              : t("settings.compaction.thresholdDelegated")
          }
        >
          <div className="flex min-w-0 max-w-full flex-wrap items-center gap-(--s1_5u)">
            <Input
              type="number"
              min={COMPACTION_THRESHOLD_MIN}
              max={COMPACTION_THRESHOLD_MAX}
              step={1}
              aria-label={t("settings.compaction.thresholdInput")}
              aria-invalid={thresholdError ? true : undefined}
              aria-describedby={thresholdError ? thresholdErrorId : undefined}
              title={t("settings.compaction.thresholdInput")}
              data-testid="global-compaction-input"
              value={threshold.draft}
              onChange={(e) => threshold.setDraft(e.target.value)}
              className="h-8 w-16 px-(--s2u) py-0 text-xs tabular-nums md:text-xs pointer-coarse:min-h-[var(--sz-control-lg)]"
            />
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="global-compaction-apply"
              disabled={threshold.parsed === null || isPending}
              className="pointer-coarse:min-h-[var(--sz-control-lg)]"
              onClick={() => {
                if (threshold.parsed !== null)
                  update({ compaction: { autoCompactThresholdPercent: threshold.parsed } });
              }}
            >
              {t("settings.compaction.apply")}
            </Button>
            <Button
              type="button"
              size="sm"
              variant="ghost"
              data-testid="global-compaction-clear"
              disabled={autoCompactThresholdPercent === null || isPending}
              className="pointer-coarse:min-h-[var(--sz-control-lg)]"
              onClick={() => update({ compaction: { autoCompactThresholdPercent: null } })}
            >
              {t("settings.compaction.reset")}
            </Button>
            {thresholdError && (
              <p
                id={thresholdErrorId}
                role="alert"
                className="t-2xs min-w-0 max-w-full basis-full text-failed wrap-anywhere"
              >
                {thresholdError}
              </p>
            )}
          </div>
        </SettingRow>
      </div>
      {typeof idleCompactEnabled === "boolean" && (
        <div data-testid="idle-compaction-setting">
          <SettingRow
            label={t("settings.compaction.idle")}
            help={t("settings.compaction.idleHelp")}
          >
            <Switch
              aria-label={t("settings.compaction.idle")}
              data-testid="idle-compaction-switch"
              checked={idleCompactEnabled}
              disabled={isPending}
              onCheckedChange={(on) => update({ compaction: { idleCompactEnabled: on } })}
            />
          </SettingRow>
        </div>
      )}
      {idleCompactEnabled === true && (
        <SettingRow
          label={t("settings.compaction.idleMin")}
          help={t("settings.compaction.idleMinHelp")}
        >
          <div className="flex min-w-0 max-w-full flex-wrap items-center gap-(--s1_5u)">
            <Input
              type="number"
              min={IDLE_COMPACTION_MIN_PERCENT}
              max={IDLE_COMPACTION_MAX_PERCENT}
              step={1}
              aria-label={t("settings.compaction.idleMinInput")}
              aria-invalid={idleMinError ? true : undefined}
              aria-describedby={idleMinError ? idleMinErrorId : undefined}
              title={t("settings.compaction.idleMinInput")}
              data-testid="idle-compaction-min-input"
              value={idleMin.draft}
              onChange={(e) => idleMin.setDraft(e.target.value)}
              className="h-8 w-16 px-(--s2u) py-0 text-xs tabular-nums md:text-xs pointer-coarse:min-h-[var(--sz-control-lg)]"
            />
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="idle-compaction-min-apply"
              disabled={idleMin.parsed === null || isPending}
              className="pointer-coarse:min-h-[var(--sz-control-lg)]"
              onClick={() => {
                if (idleMin.parsed !== null)
                  update({ compaction: { idleCompactMinUsedPercent: idleMin.parsed } });
              }}
            >
              {t("settings.compaction.apply")}
            </Button>
            {idleMinError && (
              <p
                id={idleMinErrorId}
                role="alert"
                className="t-2xs min-w-0 max-w-full basis-full text-failed wrap-anywhere"
              >
                {idleMinError}
              </p>
            )}
          </div>
        </SettingRow>
      )}
    </div>
  );
}

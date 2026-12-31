import type { AutonomyLevel, Session } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { AUTONOMY, AUTONOMY_LEVELS } from "@/components/thread/autonomy";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { applyLevels, type LevelOutcome } from "@/lib/apply-level";
import { useCapNote } from "@/lib/autonomy-cap";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import {
  type LevelChange,
  planLevelChanges,
  sessionsKeepingLevel,
} from "@/lib/project-permissions";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { PermissionScopeSections } from "./permission-scope";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";
import { useOwnerSettingsAccess } from "./use-owner-settings-access";

const SHOWN = 2;
const CARD_GRID = "flex flex-col divide-y divide-[var(--line)] p-0";

export function AutonomySettings() {
  const { settings, update, isPending } = useSettings();
  const { t } = useI18n();
  const access = useOwnerSettingsAccess();
  const disconnected = useClientDisconnected();
  const cap = settings.autonomy.ownerCap;
  const unattendedCap = settings.autonomy.unattendedCap;
  const unattendedLocked = access !== "owner" || disconnected || isPending;
  return (
    <>
      <SettingsSection
        testId="settings-owner-cap"
        title={t("settings.cap.title")}
        description={t("settings.cap.desc")}
      >
        <fieldset
          aria-label={t("settings.cap.title")}
          className={CARD_GRID}
          data-testid="owner-cap-cards"
        >
          <LevelCards
            cap="full"
            value={cap}
            onPick={(level) => update({ autonomy: { ownerCap: level } })}
          />
        </fieldset>
        <div className="t-2xs ink3 space-y-[var(--s1u)] px-[var(--s4u)] py-[var(--s3u)]">
          <p>{t("settings.cap.lowerOnly")}</p>
          <p>{t("settings.cap.coding")}</p>
          <p>{t("settings.cap.codingReadOnly")}</p>
          {cap === "full" && (
            <p className="text-fg3" data-testid="owner-cap-warning">
              {t("settings.cap.fullWarning")}
            </p>
          )}
          {cap === "supervised" && <p>{t("settings.cap.noAsk")}</p>}
          {cap === "read_only" && <p>{t("settings.cap.noReadOnly")}</p>}
        </div>
      </SettingsSection>
      <OpenSessions key={cap} cap={cap} />
      <SettingsSection
        testId="settings-unattended-cap"
        title={t("settings.cap.unattendedTitle")}
        description={t("settings.cap.unattendedDesc")}
      >
        <fieldset
          aria-label={t("settings.cap.unattendedTitle")}
          className={CARD_GRID}
          data-testid="unattended-cap-cards"
          disabled={unattendedLocked}
        >
          <LevelCards
            cap={cap}
            value={unattendedCap}
            disabled={unattendedLocked}
            onPick={(level) => update({ autonomy: { unattendedCap: level } })}
          />
        </fieldset>
        <div className="t-2xs ink3 space-y-[var(--s1u)] px-[var(--s4u)] py-[var(--s3u)]">
          <p>{t("settings.cap.unattendedLowerHint")}</p>
          {access !== "owner" && access !== "checking" && (
            <p role="status" data-testid="unattended-cap-lock-notice">
              {t("settings.cap.ownerOnly")}
            </p>
          )}
          {disconnected && (
            <p role="status" data-testid="unattended-cap-offline-notice">
              {t("settings.cap.disconnected")}
            </p>
          )}
          {unattendedCap === "full" && (
            <p className="text-fg3" data-testid="unattended-cap-warning">
              {t("settings.cap.unattendedWarning")}
            </p>
          )}
          {unattendedCap === "supervised" && <p>{t("settings.cap.noAsk")}</p>}
          {unattendedCap === "read_only" && <p>{t("settings.cap.noReadOnly")}</p>}
        </div>
      </SettingsSection>
      <SettingsSection
        title={t("settings.cap.defaultTitle")}
        description={t("settings.cap.defaultDesc")}
      >
        <fieldset
          aria-label={t("settings.cap.defaultTitle")}
          className={CARD_GRID}
          data-testid="autonomy-cards"
        >
          <LevelCards
            cap={cap}
            value={settings.autonomy.default}
            onPick={(level) => update({ autonomy: { default: level } })}
            recommended="auto"
          />
        </fieldset>
        <SettingRow label={t("settings.risky.label")} help={t("settings.risky.help")}>
          <span className="t-ui text-foreground">{t("settings.risky.value")}</span>
        </SettingRow>
      </SettingsSection>
      <PermissionScopeSections />
    </>
  );
}

function LevelCards({
  cap,
  value,
  onPick,
  recommended,
  disabled = false,
}: {
  cap: AutonomyLevel;
  value: AutonomyLevel;
  onPick: (level: AutonomyLevel) => void;
  recommended?: AutonomyLevel;
  disabled?: boolean;
}) {
  const { t } = useI18n();
  const capNote = useCapNote(cap);
  return (
    <>
      {AUTONOMY_LEVELS.map((level) => {
        const { icon: Icon } = AUTONOMY[level];
        const active = value === level;
        const lowered = capNote(level);
        return (
          <Button
            key={level}
            type="button"
            variant="unstyled"
            size="unstyled"
            aria-pressed={active}
            disabled={disabled}
            data-autonomy-level={level}
            onClick={() => {
              if (!active && !disabled) onPick(level);
            }}
            className="pick flex-col items-stretch justify-start whitespace-normal font-normal disabled:cursor-not-allowed disabled:opacity-50"
          >
            <span className="flex w-full items-center gap-[var(--s2_5u)]">
              <Icon
                className={cn(
                  "ic size-4.5 shrink-0",
                  active ? "text-[var(--fg)]" : "text-[var(--fg3)]",
                )}
                aria-hidden="true"
              />
              <span className="t-ui flex-1 font-semibold text-foreground">
                {t(`composer.level.${level}`)}
              </span>
              {level === recommended && (
                <span className="chip t-3xs py-[var(--s0_5u)] px-[var(--s2u)]">
                  {t("settings.cap.recommended")}
                </span>
              )}
            </span>
            <span className="t-2xs ink3 mt-[var(--s2u)] block leading-relaxed">
              {t(`composer.levelHint.${level}`)}
            </span>
            {lowered && <span className="t-2xs ink3 block leading-relaxed">{lowered}</span>}
            <code className="t-3xs ink4 mono mt-[var(--s2u)] block">{level}</code>
          </Button>
        );
      })}
    </>
  );
}

function OpenSessions({ cap }: { cap: AutonomyLevel }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const open = useSnapshotData((s) => sessionsKeepingLevel(s.sessions, null, cap), []);
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const [asking, setAsking] = useState(false);
  const apply = useMutation({
    mutationFn: (changes: LevelChange[]) => applyLevels(client, queryClient, changes),
    onSettled: () => setAsking(false),
  });
  const outcomes: LevelOutcome[] = apply.data ?? [];
  const changed = outcomes.filter((o) => o.updated);
  const failed = outcomes.filter((o) => o.error !== undefined);
  if (open.length === 0 && outcomes.length === 0) return null;

  const plan = planLevelChanges(open, cap, providers);
  const raised = plan.filter((c) => c.raises).length;
  const above = plan.length - raised;
  const level = t(`composer.level.${cap}`);
  const name = (s: Session) => s.title ?? s.purpose ?? t("footer.untitledRecent");
  const names = open.slice(0, SHOWN).map(name).join(", ");
  const answering = changed.filter((o) => o.updated?.status === "running").length;
  return (
    <div data-testid="settings-open-sessions">
      <SettingsSection title={t("settings.cap.openTitle")}>
        {changed.length > 0 && (
          <SettingRow
            label={t("settings.cap.changed", { count: changed.length, level })}
            help={
              answering > 0
                ? t("settings.cap.changedAnswering", { count: answering })
                : t("settings.cap.nextAnswer")
            }
          >
            {null}
          </SettingRow>
        )}
        {open.length > 0 && (
          <SettingRow
            label={t("settings.cap.differs", { count: open.length })}
            help={
              <>
                {open.length > SHOWN
                  ? t("settings.cap.namesMore", { names, count: open.length - SHOWN })
                  : names}
                {above > 0 && (
                  <span className="block">{t("settings.cap.above", { count: above })}</span>
                )}
              </>
            }
          >
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={apply.isPending}
              onClick={() => setAsking((value) => !value)}
            >
              {t(asking ? "settings.cap.cancel" : "settings.cap.changeAll")}
            </Button>
          </SettingRow>
        )}
        {asking && open.length > 0 && (
          <SettingRow
            label={t("settings.cap.confirm", { count: open.length, level })}
            help={
              raised > 0 && (
                <span className="text-fg3">
                  {t("settings.cap.confirmRaises", { count: raised })}
                </span>
              )
            }
          >
            <Button
              type="button"
              size="sm"
              disabled={apply.isPending}
              onClick={() => apply.mutate(plan)}
            >
              {t("settings.cap.confirmChange", { count: open.length })}
            </Button>
          </SettingRow>
        )}
        {failed.length > 0 && (
          <div role="alert" className="t-2xs px-[var(--s4u)] py-[var(--s3u)] text-status-failed">
            <p>{t("settings.cap.failed", { count: failed.length })}</p>
            <ul>
              {failed.map((o) => (
                <li key={o.change.session.id}>
                  {name(o.change.session)}: {o.error}
                </li>
              ))}
            </ul>
          </div>
        )}
      </SettingsSection>
    </div>
  );
}

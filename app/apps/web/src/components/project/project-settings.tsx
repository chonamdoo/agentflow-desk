import type { AutonomyLevel, Project } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { PickerFooterChoice } from "@/components/composer/model-picker/footer";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { Segmented, SettingRow, SettingsSection } from "@/components/settings/settings-ui";
import { ProjectTokenSaverRow } from "@/components/settings/token-saver";
import { AUTONOMY, AUTONOMY_LEVELS } from "@/components/thread/autonomy";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useProjectActions } from "@/lib/project-actions";
import { snapshotKey, useEnabledProviders, useSnapshotData } from "@/lib/queries";
import { SessionsKeepingLevel } from "./sessions-keeping-level";

const SETTINGS_DEFAULT = "default";

function ProjectName({ project }: { project: Project }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const [name, setName] = useState(project.name);
  const rename = useMutation({
    mutationFn: () => client.updateProject(project.id, { name: name.trim() }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: snapshotKey }),
  });
  return (
    <SettingRow label={t("project.rename")} stacked>
      <form
        className="flex flex-wrap gap-2"
        onSubmit={(event) => {
          event.preventDefault();
          if (!rename.isPending && name.trim() && name.trim() !== project.name) rename.mutate();
        }}
      >
        <Input
          className="min-w-0 flex-[1_1_14rem]"
          aria-label={t("project.rename")}
          value={name}
          required
          maxLength={100}
          disabled={rename.isPending}
          onChange={(event) => setName(event.target.value)}
        />
        <Button type="submit" disabled={rename.isPending || !name.trim() || name.trim() === project.name}>
          {t("project.rename")}
        </Button>
      </form>
      {rename.isError && <p role="alert">{t("settings.saveError")}</p>}
    </SettingRow>
  );
}

/**
 * Project page > Settings: what new sessions in this project start with (#261). The default
 * agent (provider, model and effort) and permissions override Settings for this project; the
 * New session draft starts from them, and a pick there still wins. Sessions that exist keep the
 * permissions they have (§11.2), so the ones on another level are named, with a button that
 * applies the project's level to them (`SessionsKeepingLevel`).
 */
export function ProjectSettings({ project }: { project: Project }) {
  const providers = useEnabledProviders();
  const registered = useSnapshotData(
    (s) => s.af?.projects.some((p) => p.id === project.id || p.path === project.path) ?? false,
    false,
  );
  const globalAutonomy = useSnapshotData<AutonomyLevel>(
    (s) => s.settings.autonomy.default,
    "supervised",
  );
  const { setSessionDefaults } = useProjectActions();
  const level = project.autonomy ?? globalAutonomy;
  const inherits = project.defaultProvider === null;
  const toSettings = (
    <Link
      to="/settings/$section"
      params={{ section: "providers" }}
      className="underline underline-offset-2 hover:text-foreground"
    >
      Settings → Providers → Agent sessions
    </Link>
  );

  return (
    <SettingsSection
      title="New sessions"
      description="What sessions you start in this project begin with. You can still pick something else in each new session."
    >
      {!registered && <ProjectName key={project.name} project={project} />}
      <SettingRow
        label="Default agent"
        help={
          inherits ? (
            <>Not set: new sessions use {toSettings}.</>
          ) : (
            <>Used instead of {toSettings} for this project.</>
          )
        }
      >
        <div
          className="rounded-[var(--r-md)] border border-[var(--line-2)] bg-[var(--sunk)] px-1 py-0.5"
          data-testid="project-agent"
        >
          <ModelPicker
            providers={providers}
            align="end"
            placeholder="Settings default"
            value={
              inherits
                ? null
                : {
                    provider: project.defaultProvider as string,
                    model: project.defaultModel,
                    effort: project.defaultEffort,
                  }
            }
            onChange={(next) =>
              void setSessionDefaults(project, {
                defaultProvider: next.provider,
                defaultModel: next.model,
                defaultEffort: next.effort,
              })
            }
            footer={(close) => (
              <PickerFooterChoice
                active={inherits}
                onClick={() => {
                  void setSessionDefaults(project, {
                    defaultProvider: null,
                    defaultModel: null,
                    defaultEffort: null,
                  });
                  close();
                }}
              >
                Settings default: Agent sessions in Settings
              </PickerFooterChoice>
            )}
          />
        </div>
      </SettingRow>
      <SettingRow
        label="Permissions"
        help={`What new sessions start with. Default: ${AUTONOMY[globalAutonomy].short}, from Settings → Autonomy.`}
        stacked
      >
        <Segmented<AutonomyLevel | typeof SETTINGS_DEFAULT>
          wrap
          value={project.autonomy ?? SETTINGS_DEFAULT}
          onChange={(v) =>
            void setSessionDefaults(project, { autonomy: v === SETTINGS_DEFAULT ? null : v })
          }
          options={[
            { value: SETTINGS_DEFAULT, label: "Default" },
            ...AUTONOMY_LEVELS.map((level) => ({ value: level, label: AUTONOMY[level].short })),
          ]}
        />
        <SessionsKeepingLevel projectId={project.id} level={level} />
      </SettingRow>
      <ProjectTokenSaverRow project={project} />
    </SettingsSection>
  );
}

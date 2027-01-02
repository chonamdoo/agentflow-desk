import type { AutonomyLevel, Project, ProjectMode } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { PickerFooterChoice } from "@/components/composer/model-picker/footer";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { ProjectPermissionScopeSummary } from "@/components/settings/permission-scope";
import { Segmented, SettingRow, SettingsSection } from "@/components/settings/settings-ui";
import { ProjectTokenSaverRow } from "@/components/settings/token-saver";
import { AUTONOMY_LEVELS } from "@/components/thread/autonomy";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { useOwnerCap } from "@/lib/autonomy-cap";
import { useI18n } from "@/lib/i18n";
import { useProjectActions } from "@/lib/project-actions";
import { isProjectsModesAvailable, parseCodeScopeGlobs } from "@/lib/project-mode";
import { useEnabledProviders, useOptionalSnapshotData, useSnapshotData } from "@/lib/queries";
import { CompletionChecksSettings } from "./completion-checks-settings";
import { ProjectSkillsApproval } from "./project-skills-approval";
import { SessionsKeepingLevel } from "./sessions-keeping-level";

const SETTINGS_DEFAULT = "default";
const PROJECT_MODES: readonly ProjectMode[] = ["coding", "general", "mixed"];

function ProjectModeRow({ project, projectMode }: { project: Project; projectMode: ProjectMode }) {
  const { t } = useI18n();
  const { setProjectMode } = useProjectActions();
  const savedMode: ProjectMode = projectMode;
  const savedGlobs = (project.codeScopeGlobs ?? []).join("\n");
  const [draftMode, setDraftMode] = useState<ProjectMode | null>(null);
  const [draftGlobs, setDraftGlobs] = useState<string>(savedGlobs);
  const [globError, setGlobError] = useState<"empty" | "invalid" | null>(null);
  const activeMode = draftMode ?? savedMode;

  const handleModeChange = (next: ProjectMode) => {
    setGlobError(null);
    if (next === "mixed") {
      setDraftMode("mixed");
      setDraftGlobs(savedGlobs);
      return;
    }
    setDraftMode(null);
    void setProjectMode(project, next, null);
  };

  const handleSaveScope = () => {
    const parsed = parseCodeScopeGlobs(draftGlobs);
    if ("error" in parsed) {
      setGlobError(parsed.error);
      return;
    }
    setGlobError(null);
    setDraftMode(null);
    void setProjectMode(project, "mixed", parsed.globs);
  };

  return (
    <SettingRow label={t("project.kindModeLabel")} stacked>
      <Segmented<ProjectMode>
        value={activeMode}
        onChange={handleModeChange}
        options={PROJECT_MODES.map((mode) => ({
          value: mode,
          label: t(`project.kindMode.${mode}`),
        }))}
      />
      {activeMode === "mixed" && (
        <div className="mt-2 space-y-2" data-testid="project-code-scope-editor">
          <p className="text-2xs text-muted-foreground">{t("project.codeScopeHelp")}</p>
          <Textarea
            aria-label={t("project.codeScopeLabel")}
            data-testid="project-code-scope-input"
            value={draftGlobs}
            placeholder={t("project.codeScopePlaceholder")}
            rows={2}
            onChange={(event) => {
              setDraftGlobs(event.target.value);
              setGlobError(null);
            }}
          />
          {globError && (
            <p role="alert" className="text-2xs text-[var(--failed)]">
              {t(globError === "empty" ? "project.codeScopeRequired" : "project.codeScopeInvalid")}
            </p>
          )}
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="project-code-scope-save"
            onClick={handleSaveScope}
          >
            {t("project.codeScopeSave")}
          </Button>
        </div>
      )}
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
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const modesAvailable = isProjectsModesAvailable(capabilities);
  const globalAutonomy = useSnapshotData<AutonomyLevel>(
    (s) => s.settings.autonomy.default,
    "supervised",
  );
  const { setSessionDefaults } = useProjectActions();
  const { t } = useI18n();
  const cap = useOwnerCap();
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
    <>
      <SettingsSection
        title="New sessions"
        description="What sessions you start in this project begin with. You can still pick something else in each new session."
      >
        {modesAvailable && project.projectMode && (
          <ProjectModeRow key={project.id} project={project} projectMode={project.projectMode} />
        )}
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
          help={`What new sessions start with. Default: ${t(`composer.level.${globalAutonomy}`)}, from Settings → Autonomy.`}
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
              ...AUTONOMY_LEVELS.map((level) => ({
                value: level,
                label: t(`composer.level.${level}`),
              })),
            ]}
          />
          {cap !== "full" && (
            <>
              <p className="mt-2 text-2xs text-muted-foreground" data-testid="project-owner-cap">
                {t("settings.cap.project", { level: t(`composer.level.${cap}`) })}
              </p>
              <p className="mt-2 text-2xs text-muted-foreground">
                {t("settings.cap.codingReadOnly")}
              </p>
            </>
          )}
          <ProjectPermissionScopeSummary project={project} />
          <SessionsKeepingLevel projectId={project.id} level={level} />
        </SettingRow>
        <ProjectTokenSaverRow project={project} />
      </SettingsSection>
      <CompletionChecksSettings project={project} />
      <ProjectSkillsApproval key={project.id} projectId={project.id} />
    </>
  );
}

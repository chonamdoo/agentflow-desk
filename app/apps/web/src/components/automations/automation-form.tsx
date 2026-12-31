import type { AutonomyLevel } from "@codeden/contracts";
import { ChevronRight, FolderGit2, Globe } from "lucide-react";
import { useId } from "react";
import { supportsReadOnly } from "@/components/thread/autonomy";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { useI18n } from "@/lib/i18n";
import {
  ActionKindPicker,
  AgentPicker,
  actionText,
  TriagePolicyFields,
  useSessionProvider,
  withActionText,
} from "./action-editor";
import type { AutomationDraft } from "./draft";
import { EditorSection, Field, Segmented } from "./form-bits";
import { GuardsEditor } from "./guards-editor";
import { PermissionsField } from "./permissions-field";
import { PromptField } from "./prompt-field";
import { TriggerEditor } from "./trigger-editor";

type SessionAction = Extract<AutomationDraft["action"], { type: "start_session" }>;

/** Agent and permissions of a session action. */
function AgentSection({
  action,
  onChange,
  disabled,
  defaultAutonomy,
}: {
  action: SessionAction;
  onChange: (a: SessionAction) => void;
  disabled?: boolean;
  defaultAutonomy: AutonomyLevel;
}) {
  const { t } = useI18n();
  const { provider } = useSessionProvider(action);
  return (
    <>
      <EditorSection
        title={t("automations.form.agent")}
        description={t("automations.form.agentHint")}
      >
        <AgentPicker action={action} onChange={onChange} disabled={disabled} />
      </EditorSection>
      <EditorSection
        title={t("automations.form.permissions")}
        description={t("automations.form.permissionsHint")}
      >
        <PermissionsField
          value={action.autonomy ?? defaultAutonomy}
          onChange={(autonomy) => onChange({ ...action, autonomy })}
          disabled={disabled}
          readOnlySupported={supportsReadOnly(provider)}
        />
      </EditorSection>
    </>
  );
}

/**
 * The automation editor (§10), used to create and to edit: name, target, when it runs, what it
 * does (the prompt with placeholders), the agent, its permissions, and advanced options
 * (session title, work key, guards) collapsed by default.
 */
export function AutomationForm({
  draft,
  onChange,
  disabled,
  projectTimezone,
  projectTimezoneUnset = false,
  defaultAutonomy,
  docKey,
  defaultWorkKey,
  showTimezoneRule = false,
}: {
  draft: AutomationDraft;
  onChange: (d: AutomationDraft) => void;
  disabled?: boolean;
  projectTimezone: string;
  projectTimezoneUnset?: boolean;
  defaultAutonomy: AutonomyLevel;
  /** Recreates the prompt editor when a different automation is loaded. */
  docKey: string;
  defaultWorkKey: string;
  showTimezoneRule?: boolean;
}) {
  const { t } = useI18n();
  const id = useId();
  const set = (patch: Partial<AutomationDraft>) => onChange({ ...draft, ...patch });
  const action = draft.action;
  return (
    <div className="min-w-0 space-y-5" data-testid="automation-editor">
      <EditorSection title={t("automations.form.basics")}>
        <Field label={t("automations.form.name")} htmlFor={`${id}-name`}>
          <Input
            id={`${id}-name`}
            value={draft.name}
            disabled={disabled}
            placeholder={t("automations.form.namePlaceholder")}
            onChange={(e) => set({ name: e.target.value })}
            className="t-ui"
          />
        </Field>
        <Field label={t("automations.form.description")} htmlFor={`${id}-desc`}>
          <Textarea
            id={`${id}-desc`}
            value={draft.description ?? ""}
            disabled={disabled}
            rows={2}
            placeholder={t("automations.form.descriptionPlaceholder")}
            onChange={(e) => set({ description: e.target.value || null })}
            className="min-h-0 text-base md:text-[length:var(--t-ui)]"
          />
        </Field>
        <Field label={t("automations.form.runsIn")}>
          <Segmented
            label={t("automations.form.runsIn")}
            value={draft.target}
            disabled={disabled}
            onChange={(target) => set({ target })}
            options={[
              { id: "project", label: t("automations.form.thisProject"), icon: <FolderGit2 /> },
              { id: "all_projects", label: t("automations.form.allProjects"), icon: <Globe /> },
            ]}
          />
        </Field>
      </EditorSection>

      <EditorSection title={t("automations.form.when")}>
        <TriggerEditor
          trigger={draft.trigger}
          onChange={(trigger) => set({ trigger })}
          disabled={disabled}
          projectTimezone={projectTimezone}
          projectTimezoneUnset={projectTimezoneUnset}
          allowCron={action.type !== "triage"}
          showTimezoneRule={showTimezoneRule}
          previewTargetKey={docKey}
        />
      </EditorSection>

      <EditorSection title={t("automations.form.what")}>
        <ActionKindPicker
          action={action}
          onChange={(a) => set({ action: a })}
          disabled={disabled}
        />
        {action.type === "triage" && (
          <TriagePolicyFields
            policy={action.policy}
            disabled={disabled}
            onChange={(policy) =>
              set({ action: { ...action, policy: policy as typeof action.policy } })
            }
          />
        )}
        <PromptField
          label={
            action.type === "start_session"
              ? t("automations.form.prompt")
              : action.type === "message_pm"
                ? t("automations.form.pmMessage")
                : t("automations.form.triageGuidance")
          }
          value={actionText(action)}
          onChange={(text) => set({ action: withActionText(action, text) })}
          trigger={draft.trigger}
          disabled={disabled}
          docKey={`${docKey}:${action.type}`}
          placeholder={
            action.type === "start_session" ? t("automations.form.promptPlaceholder") : "Markdown"
          }
        />
      </EditorSection>

      {action.type === "start_session" && (
        <AgentSection
          action={action}
          onChange={(a) => set({ action: a })}
          disabled={disabled}
          defaultAutonomy={defaultAutonomy}
        />
      )}

      <details className="card group" data-testid="advanced">
        <summary className="flex cursor-pointer list-none items-center gap-2 px-4 py-3 t-ui font-semibold text-fg [&::-webkit-details-marker]:hidden">
          <ChevronRight className="size-3.5 ink3 transition-transform group-open:rotate-90" />
          {t("automations.form.advanced")}
          <span className="t-3xs font-normal ink3">{t("automations.form.advancedHint")}</span>
        </summary>
        <div className="space-y-4 border-t border-line p-4">
          <div className="grid gap-4 sm:grid-cols-2">
            {action.type === "start_session" && (
              <Field label={t("automations.form.sessionTitle")} htmlFor={`${id}-title`}>
                <Input
                  id={`${id}-title`}
                  value={action.title ?? ""}
                  placeholder={t("automations.form.sessionTitlePlaceholder")}
                  disabled={disabled}
                  onChange={(e) =>
                    set({ action: { ...action, title: e.target.value || undefined } })
                  }
                  className="t-ui"
                />
              </Field>
            )}
            <Field
              label={t("automations.form.workKey")}
              htmlFor={`${id}-key`}
              help={t("automations.form.workKeyHelp")}
            >
              <Input
                id={`${id}-key`}
                value={draft.workKey ?? ""}
                placeholder={defaultWorkKey}
                disabled={disabled}
                onChange={(e) => set({ workKey: e.target.value.trim() || undefined })}
                className="font-mono t-ui"
              />
            </Field>
          </div>
          <GuardsEditor
            guards={draft.guards}
            onChange={(guards) => set({ guards })}
            disabled={disabled}
            projectTimezone={projectTimezone}
          />
        </div>
      </details>
    </div>
  );
}

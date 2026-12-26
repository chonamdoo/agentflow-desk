import type { ImageGenerationOverride, SettingsPatch } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { NumberField } from "@/components/common/number-field";
import { StatusDot } from "@/components/common/status-dot";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { describeErrorCode, describeRequestError, type ErrorMessages } from "@/lib/request-error";
import { EngineSelect, TestResult } from "./image-controls";
import { SecretField, useSecrets, withSecretStorage } from "./secret-field";
import { Segmented, SettingRow, SettingsSection, useSettings } from "./settings-ui";

const TEST_ERRORS: ErrorMessages = {
  daily_cap_exceeded: "settings.images.capReached",
  no_image_engine: "settings.images.engineHidden",
};

/** Image generation settings (§12.5): engines, the active one, caps, overrides, keys, test. */
export function ImageSettings() {
  const client = useClient();
  const queryClient = useQueryClient();
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const secrets = useSecrets();
  const ig = settings.imageGeneration;
  const projects = useSnapshotData((s) => s.projects, []);
  const [projectId, setProjectId] = useState<string>("");
  const engines = useQuery({
    networkMode: "always",
    refetchOnReconnect: "always",
    queryKey: ["image-engines", projectId, ig],
    queryFn: () => client.images.engines(projectId || null),
  });
  const recheck = () => void queryClient.invalidateQueries({ queryKey: ["image-engines"] });
  const test = useMutation({
    networkMode: "always",
    mutationFn: () => client.images.test({ projectId: projectId || undefined }),
    onSuccess: recheck,
  });
  const result = test.data;
  const testFailure = test.error
    ? describeRequestError(test.error, t, TEST_ERRORS)
    : result && !result.ok
      ? describeErrorCode(result.error?.code, t, TEST_ERRORS)
      : null;
  const override: ImageGenerationOverride | undefined = projectId
    ? ig.projects[projectId]
    : undefined;
  // Settings PATCHes deep-merge, so clearing one field replaces the whole override.
  const setOverride = async (patch: ImageGenerationOverride | null) => {
    const patchOf = (value: ImageGenerationOverride | null) =>
      ({ imageGeneration: { projects: { [projectId]: value } } }) as SettingsPatch;
    const next = patch === null ? {} : { ...override, ...patch };
    for (const k of Object.keys(next) as (keyof ImageGenerationOverride)[]) {
      if (next[k] === undefined) delete next[k];
    }
    const clearing = patch !== null && Object.values(patch).some((v) => v === undefined);
    if (patch === null || clearing || Object.keys(next).length === 0) {
      await client.updateSettings(patchOf(null));
    }
    if (Object.keys(next).length > 0) await client.updateSettings(patchOf(next));
  };
  const active = engines.data?.active;
  const engineLabel = (id: string) => engines.data?.engines.find((e) => e.id === id)?.label ?? id;

  return (
    <>
      <SettingsSection title={t("settings.images.title")} description={t("settings.images.desc")}>
        <div className="grid gap-2.5 p-4 sm:grid-cols-3" data-testid="image-engines">
          {(engines.data?.engines ?? []).map((e) => (
            <div
              key={e.id}
              className="rounded-[var(--r-lg,12px)] border border-border bg-[var(--s1,var(--card))] p-3.5 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]"
            >
              <div className="flex items-center gap-2 text-[13px] font-medium">
                <StatusDot tone={e.available ? "done" : "idle"} /> {e.label}
                {active?.engine === e.id && (
                  <span className="ml-auto rounded-full bg-[color-mix(in_oklch,var(--ember,var(--primary))_12%,transparent)] px-2 py-px text-3xs font-medium text-[var(--ember,var(--primary))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--ember,var(--primary))_28%,transparent)]">
                    {t("settings.images.active")}
                  </span>
                )}
              </div>
              <div className="mt-1 text-2xs text-muted-foreground">
                {e.reason ??
                  (e.available ? t("settings.images.ready") : t("settings.images.unavailable"))}
              </div>
              <div className="mt-1 font-mono text-3xs text-muted-foreground/80">
                {e.defaultModel}
              </div>
            </div>
          ))}
          {engines.isLoading && (
            <div className="text-xs text-muted-foreground">{t("settings.images.checking")}</div>
          )}
          {engines.isError && (
            <div role="alert" className="space-y-2 text-xs sm:col-span-3">
              <p className="text-status-failed">
                {t("settings.images.loadFailed")} {describeRequestError(engines.error, t)}
              </p>
              <Button size="sm" variant="outline" onClick={recheck}>
                {t("request.retry")}
              </Button>
            </div>
          )}
        </div>
        <SettingRow
          label={t("settings.images.engine")}
          help={
            active
              ? active.engine
                ? t("settings.images.engineUsing", {
                    label: engineLabel(active.engine),
                  })
                : (active.reason ?? t("settings.images.engineHidden"))
              : t("settings.images.engineAutoHelp")
          }
        >
          <EngineSelect
            label={t("settings.images.globalEngineLabel")}
            engines={engines.data?.engines ?? []}
            value={ig.engine}
            onChange={(engine) => engine !== "inherit" && update({ imageGeneration: { engine } })}
          />
        </SettingRow>
        <SettingRow label={t("settings.images.defaultSize")}>
          <Segmented
            value={ig.defaultSize}
            onChange={(defaultSize) => update({ imageGeneration: { defaultSize } })}
            options={[
              { value: "1024x1024", label: t("settings.images.sizeSquare") },
              { value: "1536x1024", label: t("settings.images.sizeLandscape") },
              { value: "1024x1536", label: t("settings.images.sizePortrait") },
            ]}
          />
        </SettingRow>
        <SettingRow label={t("settings.images.quality")} help={t("settings.images.qualityHelp")}>
          <Segmented
            value={ig.quality}
            onChange={(quality) => update({ imageGeneration: { quality } })}
            options={[
              { value: "auto", label: t("settings.images.qualityAuto") },
              { value: "low", label: t("settings.images.qualityLow") },
              { value: "medium", label: t("settings.images.qualityMedium") },
              { value: "high", label: t("settings.images.qualityHigh") },
            ]}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.images.dailyCap")}
          help={
            engines.data
              ? t("settings.images.dailyCapUsage", { total: engines.data.usage.total })
              : t("settings.images.dailyCapHelp")
          }
        >
          <NumberField
            min={0}
            aria-label={t("settings.images.dailyCapAria")}
            value={ig.dailyCap}
            onChange={(dailyCap) => update({ imageGeneration: { dailyCap } })}
            wrapperClassName="w-24"
            className="h-8 text-xs"
          />
        </SettingRow>
        <SettingRow
          label={t("settings.images.geminiKey")}
          help={withSecretStorage(t("settings.images.geminiKeyHelp"), secrets.data?.backend, t)}
        >
          <SecretField secret="gemini.apiKey" label="Gemini key" onChange={recheck} />
        </SettingRow>
        <SettingRow
          label={t("settings.images.openaiKey")}
          help={withSecretStorage(t("settings.images.openaiKeyHelp"), secrets.data?.backend, t)}
        >
          <SecretField secret="openai.apiKey" label="OpenAI key" onChange={recheck} />
        </SettingRow>
        <SettingRow
          label={t("settings.images.testEngine")}
          help={t("settings.images.testEngineHelp")}
          stacked
        >
          <TestResult
            result={result}
            failure={testFailure && `${t("settings.images.testFailed")} ${testFailure}`}
            engineLabel={result?.engine ? engineLabel(result.engine) : ""}
            pending={test.isPending}
            onTest={() => test.mutate()}
          />
        </SettingRow>
      </SettingsSection>

      <SettingsSection
        title={t("settings.images.overrideTitle")}
        description={t("settings.images.overrideDesc")}
      >
        <SettingRow label={t("settings.images.project")}>
          <Select
            value={projectId || "none"}
            onValueChange={(v) => setProjectId(v === "none" ? "" : v)}
          >
            <SelectTrigger
              size="sm"
              className="w-48"
              aria-label={t("settings.images.overrideProjectAria")}
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="none">{t("settings.images.chooseProject")}</SelectItem>
              {projects.map((p) => (
                <SelectItem key={p.id} value={p.id}>
                  {p.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </SettingRow>
        {projectId && (
          <>
            <SettingRow label={t("settings.images.projectEngine")}>
              <EngineSelect
                label={t("settings.images.projectEngineAria")}
                inherit
                engines={engines.data?.engines ?? []}
                value={override?.engine ?? "inherit"}
                onChange={(v) => void setOverride({ engine: v === "inherit" ? undefined : v })}
              />
            </SettingRow>
            <SettingRow
              label={t("settings.images.projectCap")}
              help={
                engines.data
                  ? t("settings.images.projectCapHelp", {
                      cap: engines.data.dailyCap,
                      used: engines.data.usage.byProject[projectId] ?? 0,
                    })
                  : undefined
              }
            >
              <NumberField
                optional
                min={0}
                aria-label={t("settings.images.projectCap")}
                placeholder={t("settings.images.globalPlaceholder")}
                value={override?.dailyCap}
                onChange={(dailyCap) => void setOverride({ dailyCap: dailyCap ?? undefined })}
                wrapperClassName="w-24"
                className="h-8 text-xs"
              />
            </SettingRow>
            <SettingRow label={t("settings.images.removeOverride")}>
              <Button
                size="sm"
                variant="outline"
                disabled={!override}
                onClick={() => void setOverride(null)}
              >
                {t("settings.images.useGlobal")}
              </Button>
            </SettingRow>
          </>
        )}
      </SettingsSection>
    </>
  );
}

import type { AutomationTemplate } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { Check, FileCode2, GitBranch, Pencil, Plus, Sparkles } from "lucide-react";
import type { CSSProperties } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import { automationKeys, useAutomations, useAutomationTemplates } from "@/lib/automations";
import { useI18n } from "@/lib/i18n";
import { useProject } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { triggerIcon } from "./automation-row";
import { describeTrigger, TRIGGER_TYPE_LABEL } from "./meta";

const TEMPLATE_SKELETON_KEYS = ["sk-1", "sk-2", "sk-3", "sk-4", "sk-5", "sk-6"] as const;

function TemplateCard({
  template,
  added,
  unavailable,
  onAdd,
  busy,
  projectId,
}: {
  template: AutomationTemplate;
  added: boolean;
  unavailable: boolean;
  onAdd: (enable: boolean) => void;
  busy: boolean;
  projectId: string;
}) {
  const { t } = useI18n();
  const Icon = triggerIcon[template.trigger.type];
  return (
    <div className="card flex flex-col p-4" data-testid="template-card" data-template={template.id}>
      <div className="flex items-start gap-3">
        <span className="flex size-8 shrink-0 items-center justify-center rounded-[var(--r-md)] bg-[var(--s2)] ink3 shadow-[inset_0_0_0_1px_var(--line)]">
          <Icon className="size-4" />
        </span>
        <div className="min-w-0 flex-1">
          <h3 className="t-ui font-semibold text-fg">{template.name}</h3>
          <p className="t-3xs ink3">{describeTrigger(template.trigger)}</p>
        </div>
        {template.starter && (
          <span
            className="chip t-3xs py-0.5 px-2"
            data-tone="needs"
            style={{ "--tone": "var(--ember)" } as CSSProperties}
          >
            Starter
          </span>
        )}
      </div>
      <p className="mt-2.5 line-clamp-3 flex-1 t-2xs leading-relaxed ink3">
        {template.description}
      </p>
      <div className="mt-3 flex flex-wrap items-center gap-1.5">
        <span className="chip t-3xs py-0.5 px-2" data-trigger-chip={template.trigger.type}>
          {TRIGGER_TYPE_LABEL[template.trigger.type]}
        </span>
        <span className="chip t-3xs py-0.5 px-2">
          {t(`automations.action.${template.action.type}`)}
        </span>
        <span className="chip t-3xs py-0.5 px-2">
          {t(`automations.guards.${template.guards.overlapPolicy}`)}
        </span>
        {template.requiresGithub && (
          <span className="chip t-3xs py-0.5 px-2">
            <GitBranch className="size-3" /> GitHub
          </span>
        )}
        {template.source === "global_file" && template.path && (
          <span
            className="flex items-center gap-1 truncate font-mono t-3xs ink3"
            title={template.path}
          >
            <FileCode2 className="size-3" /> {template.path.split(/[\\/]/).at(-1)}
          </span>
        )}
      </div>
      <div className="mt-3 flex items-center gap-1.5 border-t border-line pt-3">
        {unavailable ? (
          <span className="t-2xs ink3">Needs a GitHub project</span>
        ) : (
          <>
            <Button size="xs" variant="action" className="btn action sm" asChild>
              <Link
                to="/projects/$projectId/automations/new"
                params={{ projectId }}
                search={{ template: template.id }}
              >
                <Pencil /> Use template
              </Link>
            </Button>
            {added ? (
              <span className="flex items-center gap-1 t-2xs text-[var(--done)]">
                <Check className="size-3.5" /> In this project
              </span>
            ) : (
              <Button
                size="xs"
                variant="ghost"
                className="btn ghost sm"
                onClick={() => onAdd(true)}
                disabled={busy}
              >
                <Plus /> Add and enable
              </Button>
            )}
          </>
        )}
      </div>
    </div>
  );
}

export function formatStarterSetToast(
  automations: ReadonlyArray<{ readonly id: string; readonly enabled: boolean }>,
  existingIds: ReadonlySet<string>,
  existingKnown: boolean,
  isKo: boolean,
): string {
  if (!existingKnown) {
    return isKo ? "기본 묶음을 적용했어요" : "Starter set applied";
  }
  if (automations.length === 0) {
    return isKo
      ? "이 프로젝트에 적용할 기본 묶음 항목이 없어요"
      : "No starter automations apply to this project";
  }
  const addedCount = automations.filter((item) => !existingIds.has(item.id)).length;
  const keptOnCount = automations.filter((item) => existingIds.has(item.id) && item.enabled).length;
  if (addedCount > 0 && keptOnCount > 0) {
    return isKo
      ? `기본 묶음 ${addedCount}개를 꺼진 상태로 추가했어요 (이미 켜 둔 ${keptOnCount}개는 유지)`
      : `Added ${addedCount} starter automations turned off (${keptOnCount} already on kept on)`;
  }
  if (addedCount > 0) {
    return isKo
      ? `기본 묶음 ${addedCount}개를 꺼진 상태로 추가했어요`
      : `Starter set added off: ${addedCount} automations`;
  }
  if (keptOnCount > 0) {
    return isKo
      ? `기본 묶음이 이미 모두 들어 있어요 (켜 둔 ${keptOnCount}개 유지)`
      : `Starter set already added (${keptOnCount} on kept on)`;
  }
  return isKo
    ? `기본 묶음 ${automations.length}개가 이미 꺼진 상태로 들어 있어요`
    : `Starter set already added (${automations.length} off)`;
}

export function TemplatesGallery({ projectId }: { projectId: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const project = useProject(projectId);
  const templates = useAutomationTemplates();
  const { data } = useAutomations(projectId);
  const refresh = () => void queryClient.invalidateQueries({ queryKey: automationKeys.all });
  const added = new Set(
    (data?.automations ?? [])
      .filter((i) => i.automation.target.type === "project")
      .map((i) => i.automation.templateId),
  );
  const add = useMutation({
    mutationFn: async (v: { template: AutomationTemplate; enable: boolean }) => {
      await client.automations.validateArgs({
        projectId,
        trigger: v.template.trigger,
        guards: v.template.guards,
        ...(v.template.guards.quietHours ? { quietHours: v.template.guards.quietHours } : {}),
      });
      return client.automations.create({ templateId: v.template.id, projectId, enabled: v.enable });
    },
    onSuccess: (item, v) => {
      refresh();
      toast.success(`${v.template.name} added${v.enable ? " and on" : ""}`, {
        action: {
          label: "Edit",
          onClick: () =>
            void navigate({
              to: "/projects/$projectId/automations/$automationId",
              params: { projectId, automationId: item.automation.id },
            }),
        },
      });
    },
    onError: (e) => toast.error("Couldn't add the automation", { description: e.message }),
  });
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const starter = useMutation({
    mutationFn: () => {
      const existingKnown = data !== undefined;
      const existingIds = new Set(
        (data?.automations ?? [])
          .filter((item) => item.automation.target.type === "project")
          .map((item) => item.automation.id),
      );
      return client.automations
        .starterSet(projectId, false)
        .then((res) => ({ automations: res.automations, existingIds, existingKnown }));
    },
    onSuccess: ({ automations, existingIds, existingKnown }) => {
      refresh();
      toast.success(formatStarterSetToast(automations, existingIds, existingKnown, isKo));
    },
    onError: (e) =>
      toast.error(isKo ? "기본 묶음을 추가하지 못했어요" : "Couldn't add the starter set", {
        description: e.message,
      }),
  });
  const isGithub = project?.kind === "github";

  return (
    <div className="space-y-5">
      <div className="card flex flex-wrap items-center gap-3 border-[color-mix(in_oklch,var(--ember)_28%,var(--line))] bg-[color-mix(in_oklch,var(--ember)_6%,var(--s1))] px-4 py-3.5">
        <Sparkles className="size-4 text-[var(--ember)]" />
        <div className="min-w-0 flex-1">
          <p className="t-ui font-semibold text-fg">{isKo ? "기본 묶음" : "Starter set"}</p>
          <p className="t-2xs ink3">
            {isKo
              ? "이 프로젝트에 맞는 기본 묶음 항목을 꺼진 상태로 추가해요. 이미 켜 둔 항목은 그대로 유지되고, 원할 때 하나씩 켤 수 있어요."
              : "Adds Starter templates that fit this project turned off. Automations you already enabled stay on."}
          </p>
        </div>
        <Button
          size="sm"
          variant="action"
          className="btn action sm"
          data-testid="add-starter-set-btn"
          onClick={() => starter.mutate()}
          disabled={starter.isPending}
        >
          {isKo ? "기본 묶음 추가" : "Add starter set"}
        </Button>
      </div>
      <div
        className={cn("grid gap-3 sm:grid-cols-2 xl:grid-cols-3")}
        data-testid="templates-gallery"
      >
        {templates.isLoading &&
          TEMPLATE_SKELETON_KEYS.map((k) => <Skeleton key={k} className="h-48 rounded-xl" />)}
        {templates.data?.map((t) => (
          <TemplateCard
            key={t.id}
            template={t}
            added={added.has(t.id)}
            unavailable={t.requiresGithub && !isGithub}
            busy={add.isPending}
            projectId={projectId}
            onAdd={(enable) => add.mutate({ template: t, enable })}
          />
        ))}
      </div>
    </div>
  );
}

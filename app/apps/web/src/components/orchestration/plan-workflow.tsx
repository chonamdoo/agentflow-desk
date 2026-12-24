import type { PlannedWorkflow } from "@codeden/contracts";
import { type MessageKey, useI18n } from "@/lib/i18n";

const REFUSAL_KEYS: ReadonlyMap<string, MessageKey> = new Map([
  ["composition_changed", "role.swarmWorkflowChanged"],
  ["composition_not_shown", "role.swarmWorkflowNotShown"],
  ["composition_not_found", "role.swarmWorkflowNotFound"],
  ["composition_invalid", "role.swarmWorkflowInvalid"],
  ["composition_needs_managed", "role.swarmWorkflowNeedsManaged"],
]);

const ENDING_KEYS: ReadonlyMap<string, MessageKey> = new Map([
  ["report", "role.swarmWorkflowReport"],
  ["pr", "role.swarmWorkflowPr"],
]);

export function planRefusalToast(
  { code, message }: { readonly code?: unknown; readonly message: string },
  t: (key: MessageKey) => string,
  summary?: string,
): readonly [title: string, options: { readonly description?: string }] {
  const key = typeof code === "string" ? REFUSAL_KEYS.get(code) : undefined;
  if (!key) return [message, { description: summary }];
  return [t(key), { description: [summary, message].filter(Boolean).join(" · ") }];
}

export type ShownWorkflows = [] | [{ readonly compositionsShown: true }];

export function shownWorkflows(
  slices: readonly { readonly composition?: PlannedWorkflow | null }[],
): ShownWorkflows {
  return slices.some((slice) => slice.composition) ? [{ compositionsShown: true }] : [];
}

export function PlanWorkflow({
  sliceRef,
  workflow,
}: {
  readonly sliceRef: string;
  readonly workflow: PlannedWorkflow | null | undefined;
}) {
  const { t } = useI18n();
  if (!workflow) return null;
  const endingKey = ENDING_KEYS.get(workflow.disposition ?? "");
  return (
    <div data-testid={`swarm-slice-workflow-${sliceRef}`} className="space-y-0.5 break-words">
      <p className="text-xs text-fg2">
        {t("role.swarmWorkflow", { label: workflow.label })}
        {endingKey && ` · ${t(endingKey)}`}
      </p>
      <div className="break-all font-mono text-xs text-fg3">
        {workflow.selector} · {workflow.sha256.slice(0, 12)}
      </div>
    </div>
  );
}

import { type ProviderInfo, ReasoningEffort } from "@codeden/contracts";
import { ChevronDown } from "lucide-react";
import { useId, useMemo, useState } from "react";
import {
  evaluateAfStartProviderBlock,
  readSnapshotProviderDescriptors,
} from "@/components/af/af-provider-policy";
import { DEFAULT_MODEL_ID } from "@/components/composer/model-picker/logic";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { Badge, Button, Well } from "@/components/ui/design-system";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import type { RevisedSwarmSlice, SwarmBatchSliceDetail } from "@/lib/api/feature-apis";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { PlanWorkflow, planRefusalToast } from "./plan-workflow";

const NO_PROVIDERS: ProviderInfo[] = [];
const NONE_DISABLED: string[] = [];

const REFUSAL_KEYS: ReadonlyMap<string, MessageKey> = new Map([
  ["plan_sha_mismatch", "role.swarmEditStale"],
  ["plan_already_consumed", "role.swarmEditClosed"],
  ["plan_not_found", "role.swarmEditClosed"],
  ["scope_rejected", "role.swarmEditScopeRejected"],
  ["unsupported_af_coding_provider", "role.swarmEditProviderRefused"],
]);

interface Problem {
  readonly text: string;
  readonly detail?: string;
}

export type SliceDraft = Omit<RevisedSwarmSlice, "ownedPaths"> & {
  readonly paths: string;
  readonly composition: SwarmBatchSliceDetail["composition"];
};

export function toDraft(slice: SwarmBatchSliceDetail): SliceDraft {
  return {
    ref: slice.ref,
    composition: slice.composition,
    task: slice.task ?? "",
    paths: slice.ownedPaths.join("\n"),
    acceptanceCommand: slice.acceptanceCommand,
    provider: slice.provider,
    model: slice.model,
    effort: slice.effort,
  };
}

function splitPaths(paths: string): string[] {
  return paths
    .split("\n")
    .map((path) => path.trim())
    .filter(Boolean);
}

function hasBlank(draft: SliceDraft): boolean {
  return (
    !draft.task.trim() ||
    !draft.acceptanceCommand.trim() ||
    !draft.model.trim() ||
    splitPaths(draft.paths).length === 0
  );
}

function findShared(drafts: readonly SliceDraft[]): number {
  const taken = new Set<string>();
  return drafts.findIndex((draft) => {
    const paths = splitPaths(draft.paths);
    const shared = paths.some((path) => taken.has(path));
    for (const path of paths) taken.add(path);
    return shared;
  });
}

function saveProblem(error: unknown, t: (key: MessageKey) => string): Problem {
  const { code, message } = error as { readonly code?: unknown; readonly message: string };
  const key = typeof code === "string" ? REFUSAL_KEYS.get(code) : undefined;
  if (key) return { text: t(key), detail: message };
  const [title, { description }] = planRefusalToast({ code, message }, t);
  return title === message
    ? { text: t("role.swarmEditFailed"), detail: message }
    : { text: title, detail: description };
}

function usePlanProviders(): ProviderInfo[] {
  const providers = useSnapshotData((s) => s.runner.providers, NO_PROVIDERS);
  const disabledProviders = useSnapshotData((s) => s.settings.providers.disabled, NONE_DISABLED);
  const executionMatrix = useOptionalSnapshotData((s) => s.executionMatrix, undefined);
  const providerDescriptors = useOptionalSnapshotData(
    (s) => readSnapshotProviderDescriptors(s),
    undefined,
  );
  return useMemo(
    () =>
      providers
        .filter(
          (provider) =>
            !evaluateAfStartProviderBlock({
              providerId: provider.id,
              disabledProviders,
              runnerProviders: providers,
              executionMatrix,
              providerDescriptors,
            }),
        )
        .map((provider) => ({
          ...provider,
          models: provider.models.filter((model) => model.id !== DEFAULT_MODEL_ID),
        })),
    [providers, disabledProviders, executionMatrix, providerDescriptors],
  );
}

function focusOnOpen(heading: HTMLHeadingElement | null): void {
  heading?.focus();
}

function CardHead({ title, note }: { readonly title: string; readonly note: string }) {
  const { t } = useI18n();
  return (
    <div className="flex items-start justify-between gap-2">
      <div className="min-w-0 space-y-0.5">
        <h3 ref={focusOnOpen} tabIndex={-1} className="font-semibold outline-none">
          {title}
        </h3>
        <p className="text-xs text-fg2">{note}</p>
      </div>
      <Badge tone="idle" className="shrink-0">
        {t("role.swarmEditNotStarted")}
      </Badge>
    </div>
  );
}

export function PlanEditForm({
  drafts,
  stale,
  locked,
  saving,
  onChange,
  onSave,
  onClose,
}: {
  readonly drafts: readonly SliceDraft[];
  readonly stale: boolean;
  readonly locked: boolean;
  readonly saving: boolean;
  readonly onChange: (drafts: readonly SliceDraft[]) => void;
  readonly onSave: (slices: readonly RevisedSwarmSlice[]) => Promise<unknown>;
  readonly onClose: () => void;
}) {
  const { t } = useI18n();
  const fieldId = useId();
  const providers = usePlanProviders();
  const [openRef, setOpenRef] = useState(drafts[0]?.ref ?? null);
  const [checked, setChecked] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const notice = stale ? { text: t("role.swarmEditStale") } : problem;
  const cannotSave = locked || saving || stale;

  const change = (ref: string, next: Partial<SliceDraft>) => {
    setProblem(null);
    onChange(drafts.map((draft) => (draft.ref === ref ? { ...draft, ...next } : draft)));
  };

  const save = async () => {
    if (cannotSave) return;
    setChecked(true);
    const point = (index: number, key: MessageKey) => {
      setOpenRef(drafts[index]?.ref ?? null);
      setProblem({ text: t(key, { number: index + 1 }) });
    };
    const blank = drafts.findIndex(hasBlank);
    if (blank >= 0) return point(blank, "role.swarmEditBlank");
    const shared = findShared(drafts);
    if (shared >= 0) return point(shared, "role.swarmEditOverlap");
    setProblem(null);
    try {
      await onSave(
        drafts.map(({ paths, composition: _kept, ...draft }) => ({
          ...draft,
          ownedPaths: splitPaths(paths),
        })),
      );
    } catch (error) {
      setProblem(saveProblem(error, t));
    }
  };

  const summarize = (draft: SliceDraft) => {
    const provider = providers.find((item) => item.id === draft.provider);
    const model = provider?.models.find((item) => item.id === draft.model);
    return [
      provider?.displayName ?? draft.provider,
      model?.label ?? draft.model,
      splitPaths(draft.paths).join(", "),
    ]
      .filter(Boolean)
      .join(" · ");
  };

  return (
    <form
      data-testid="swarm-edit-form"
      className="space-y-2.5"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <CardHead title={t("role.swarmEditTitle")} note={t("role.swarmEditNote")} />
      <ul className="divide-y divide-line">
        {drafts.map((draft, index) => {
          const open = draft.ref === openRef;
          const id = `${fieldId}-${index}`;
          const invalid = (blank: boolean) => (checked && blank ? true : undefined);
          return (
            <li key={draft.ref} data-testid={`swarm-edit-slice-${draft.ref}`} className="py-1.5">
              <button
                type="button"
                aria-expanded={open}
                aria-controls={open ? `${id}-fields` : undefined}
                className="flex w-full items-center justify-between gap-2 rounded-[var(--r-md)] py-1 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
                onClick={() => setOpenRef(open ? null : draft.ref)}
              >
                <span className="min-w-0 space-y-0.5">
                  <span className="block truncate font-semibold">
                    {index + 1}. {draft.task.trim().split("\n")[0]}
                  </span>
                  <span className="block truncate text-xs text-fg2">{summarize(draft)}</span>
                </span>
                <ChevronDown
                  aria-hidden
                  className={cn("size-4 shrink-0 text-fg3", open && "rotate-180")}
                />
              </button>
              {open && (
                <div id={`${id}-fields`} className="space-y-2.5 pt-1.5 pb-1">
                  <div className="space-y-1">
                    <Label htmlFor={`${id}-task`}>{t("role.swarmEditTask")}</Label>
                    <Textarea
                      id={`${id}-task`}
                      className="md:text-[length:var(--t-ui)]"
                      value={draft.task}
                      placeholder={t("role.swarmEditTaskHint")}
                      disabled={saving}
                      aria-invalid={invalid(!draft.task.trim())}
                      onChange={(event) => change(draft.ref, { task: event.target.value })}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor={`${id}-paths`}>{t("role.swarmEditPaths")}</Label>
                    <Textarea
                      id={`${id}-paths`}
                      rows={1}
                      className="min-h-0 md:text-[length:var(--t-ui)]"
                      value={draft.paths}
                      placeholder={t("role.swarmEditPathsHint")}
                      disabled={saving}
                      aria-invalid={invalid(splitPaths(draft.paths).length === 0)}
                      onChange={(event) => change(draft.ref, { paths: event.target.value })}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor={`${id}-done`}>{t("role.swarmEditDone")}</Label>
                    <Input
                      id={`${id}-done`}
                      value={draft.acceptanceCommand}
                      placeholder={t("role.swarmEditDoneHint")}
                      disabled={saving}
                      aria-invalid={invalid(!draft.acceptanceCommand.trim())}
                      onChange={(event) =>
                        change(draft.ref, { acceptanceCommand: event.target.value })
                      }
                    />
                  </div>
                  <div className="space-y-1 [&_.model-field]:justify-start [&_.model-field>svg:last-child]:ml-auto">
                    <p className="text-[var(--t-ui)] leading-[var(--lh-ui)] font-semibold">
                      {t("role.swarmEditModel")}
                    </p>
                    <ModelPicker
                      providers={providers}
                      accounts={[]}
                      value={{
                        provider: draft.provider,
                        model: draft.model,
                        effort: ReasoningEffort.safeParse(draft.effort).data ?? null,
                      }}
                      disabled={saving}
                      triggerVariant="field"
                      onChange={(next) => {
                        if (!next.model) return;
                        change(draft.ref, {
                          provider: next.provider,
                          model: next.model,
                          effort: next.effort,
                        });
                      }}
                    />
                  </div>
                  <PlanWorkflow sliceRef={draft.ref} workflow={draft.composition} />
                </div>
              )}
            </li>
          );
        })}
      </ul>
      {notice && (
        <Well tone="refusal" role="alert" data-testid="swarm-edit-problem">
          <p className="text-xs text-fg">{notice.text}</p>
          {notice.detail && (
            <p className="break-words text-xs text-fg3">
              {t("role.swarmEditDetail", { reason: notice.detail })}
            </p>
          )}
        </Well>
      )}
      <div className="flex flex-wrap gap-2">
        <Button type="submit" size="sm" data-testid="swarm-edit-save" disabled={cannotSave}>
          {t(saving ? "role.swarmEditSaving" : "role.swarmEditSave")}
        </Button>
        <Button
          type="button"
          size="sm"
          variant="outline"
          data-testid="swarm-edit-cancel"
          disabled={saving}
          onClick={onClose}
        >
          {t("role.swarmEditCancel")}
        </Button>
      </div>
    </form>
  );
}

export function PlanEdited({
  locked,
  onView,
  onEdit,
}: {
  readonly locked: boolean;
  readonly onView: () => void;
  readonly onEdit: () => void;
}) {
  const { t } = useI18n();
  return (
    <div data-testid="swarm-edit-saved" className="space-y-2.5">
      <CardHead title={t("role.swarmEditedTitle")} note={t("role.swarmEditedNote")} />
      <div className="flex flex-wrap gap-2">
        <Button size="sm" data-testid="swarm-edit-view" disabled={locked} onClick={onView}>
          {t("role.swarmEditedView")}
        </Button>
        <Button
          size="sm"
          variant="outline"
          data-testid="swarm-edit-again"
          disabled={locked}
          onClick={onEdit}
        >
          {t("role.swarmEditedAgain")}
        </Button>
      </div>
    </div>
  );
}

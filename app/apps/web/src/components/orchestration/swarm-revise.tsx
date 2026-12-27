import { useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import type { SwarmBatchDetail, SwarmBatchRevisedSlice } from "@/lib/api/feature-apis";
import { useI18n } from "@/lib/i18n";

interface SliceDraft {
  readonly ref: string;
  readonly task: string;
  readonly paths: string;
  readonly command: string;
  readonly provider: string;
  readonly model: string;
  readonly checked: boolean;
}

function draftsOf(batch: SwarmBatchDetail): SliceDraft[] {
  return batch.slices.map((slice) => ({
    ref: slice.ref,
    task: slice.task ?? "",
    paths: slice.ownedPaths.join("\n"),
    command: slice.acceptanceCommand,
    provider: slice.provider,
    model: slice.model,
    checked: slice.ownedPaths.length > 0 || slice.acceptanceCommand !== "",
  }));
}

const pathLines = (text: string) =>
  text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);

function revisedSlice(draft: SliceDraft): SwarmBatchRevisedSlice {
  return {
    ref: draft.ref,
    task: draft.task.trim(),
    ownedPaths: draft.checked ? pathLines(draft.paths) : [],
    acceptanceCommand: draft.checked ? draft.command.trim() : "",
    provider: draft.provider,
    model: draft.model,
  };
}

const complete = (draft: SliceDraft) =>
  draft.task.trim() !== "" &&
  !draft.task.trim().startsWith("-") &&
  (!draft.checked || (pathLines(draft.paths).length > 0 && draft.command.trim() !== ""));

export function SwarmReviseForm({
  batch,
  disabled,
  onSave,
  onClose,
}: {
  readonly batch: SwarmBatchDetail;
  readonly disabled: boolean;
  readonly onSave: (slices: readonly SwarmBatchRevisedSlice[]) => void;
  readonly onClose: () => void;
}) {
  const { t } = useI18n();
  const formId = useId();
  const [drafts, setDrafts] = useState(() => draftsOf(batch));
  const edit = (ref: string, patch: Partial<SliceDraft>) =>
    setDrafts((current) =>
      current.map((draft) => (draft.ref === ref ? { ...draft, ...patch } : draft)),
    );

  return (
    <form
      data-testid="swarm-batch-revise-form"
      className="space-y-2"
      onSubmit={(event) => {
        event.preventDefault();
        if (!disabled && drafts.every(complete)) onSave(drafts.map(revisedSlice));
      }}
    >
      {drafts.map((draft) => (
        <fieldset
          key={draft.ref}
          className="min-w-0 space-y-1 rounded-[var(--r-md)] border border-line p-2"
        >
          <legend className="px-1 font-semibold">{draft.ref}</legend>
          <label className="flex flex-col gap-1 text-xs" htmlFor={`${formId}-${draft.ref}-task`}>
            {t("role.swarmReviseTask")}
            <Textarea
              id={`${formId}-${draft.ref}-task`}
              data-testid={`swarm-revise-task-${draft.ref}`}
              value={draft.task}
              maxLength={8000}
              onChange={(event) => edit(draft.ref, { task: event.target.value })}
            />
          </label>
          {draft.checked && (
            <>
              <label
                className="flex flex-col gap-1 text-xs"
                htmlFor={`${formId}-${draft.ref}-paths`}
              >
                {t("role.swarmRevisePaths")}
                <Textarea
                  id={`${formId}-${draft.ref}-paths`}
                  data-testid={`swarm-revise-paths-${draft.ref}`}
                  className="font-mono"
                  value={draft.paths}
                  onChange={(event) => edit(draft.ref, { paths: event.target.value })}
                />
              </label>
              <label
                className="flex flex-col gap-1 text-xs"
                htmlFor={`${formId}-${draft.ref}-command`}
              >
                {t("role.swarmReviseCommand")}
                <Input
                  id={`${formId}-${draft.ref}-command`}
                  data-testid={`swarm-revise-command-${draft.ref}`}
                  className="font-mono"
                  value={draft.command}
                  maxLength={512}
                  onChange={(event) => edit(draft.ref, { command: event.target.value })}
                />
              </label>
            </>
          )}
        </fieldset>
      ))}
      <div className="flex flex-wrap gap-2">
        <Button
          type="submit"
          size="sm"
          data-testid="swarm-batch-revise-save"
          disabled={disabled || !drafts.every(complete)}
        >
          {t("role.swarmReviseSave")}
        </Button>
        <Button type="button" size="sm" variant="ghost" onClick={onClose}>
          {t("role.swarmReviseCancel")}
        </Button>
      </div>
    </form>
  );
}

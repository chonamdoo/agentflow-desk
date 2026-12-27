import type { ItemOf } from "@codeden/contracts";
import { createPortal } from "react-dom";
import { NaraRow, NaraSheet } from "@/components/nara";
import { useI18n } from "@/lib/i18n";

export function SubtasksSheet({
  open,
  subtasks,
  onSelect,
  onClose,
}: {
  open: boolean;
  subtasks: readonly ItemOf<"subagent">[];
  onSelect: (childThreadId: string) => void;
  onClose: () => void;
}) {
  const { t } = useI18n();
  if (!open) return null;
  return createPortal(
    <NaraSheet
      open
      title={t("thread.subtasks", { count: subtasks.length })}
      closeLabel={t("common.close")}
      onClose={onClose}
    >
      <div data-testid="subtasks-sheet" className="flex flex-col gap-[calc(var(--s1u)/2)]">
        {subtasks.map((item) => (
          <NaraRow
            key={item.id}
            testId="subtask-row"
            title={item.description ?? t("usage.cost.subagentFallback")}
            subtitle={item.agentType ?? undefined}
            state={item.status === "failed" ? "failed" : "default"}
            trailing={
              item.status === "in_progress"
                ? t("status.run.running")
                : t(`status.subagent.${item.status}`)
            }
            onSelect={() => onSelect(item.childThreadId)}
          />
        ))}
      </div>
    </NaraSheet>,
    document.body,
  );
}

import type { AfRun } from "@codeden/contracts";
import { Check, CheckCircle2, HelpCircle } from "lucide-react";
import { Button } from "@/components/ui/button";

export type ExecuteAf = (
  op: string,
  body: Record<string, unknown>,
  successMsg: string,
) => Promise<boolean>;

export function AfCardActions({
  actions,
  projectId,
  runId,
  busy,
  executeAf,
}: {
  actions: NonNullable<AfRun["actions"]>;
  projectId: string;
  runId: string;
  busy: boolean;
  executeAf: ExecuteAf;
}) {
  return actions.map((act, index) => {
    const actOp = act.op as string;
    const actLabel = (act.label as string) || actOp;
    const actionKey = `${runId}-${index}-${actOp}-${actLabel}-${(act.argv as string[] | undefined)?.join("_") || act.question || act.delta || ""}`;
    if (actOp === "approve") {
      return (
        <Button
          key={actionKey}
          size="sm"
          variant="default"
          disabled={busy}
          data-testid={`af-action-approve-${index}`}
          onClick={() =>
            void executeAf(
              "act",
              { project: projectId, run: runId, op: "approve", index },
              "승인되었습니다.",
            )
          }
        >
          <Check className="mr-1 size-3" />
          {actLabel || "승인"}
        </Button>
      );
    }
    if (actOp === "spec_approve" || actOp === "spec_confirm") {
      return (
        <Button
          key={actionKey}
          size="sm"
          variant="default"
          disabled={busy}
          data-testid={`af-action-spec-${index}`}
          onClick={() =>
            void executeAf(
              "act",
              { project: projectId, run: runId, op: actOp, index },
              "규격이 승인되었습니다.",
            )
          }
        >
          <CheckCircle2 className="mr-1 size-3" />
          {actLabel || "규격 승인"}
        </Button>
      );
    }
    if (actOp === "decide") {
      const choices = Array.isArray(act.choices) ? (act.choices as Array<{ label: string }>) : [];
      const question = typeof act.question === "string" ? act.question : undefined;
      return (
        <div key={actionKey} className="flex flex-col gap-1.5 w-full pt-1">
          {question && <span className="text-2xs font-medium text-foreground">{question}</span>}
          <div className="flex flex-wrap items-center gap-1">
            {choices
              .map((c, cIdx) => ({
                key: `${actionKey}-${cIdx}-${c.label}`,
                label: c.label,
                choiceIndex: cIdx,
              }))
              .map((c) => (
                <Button
                  key={c.key}
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  data-testid={`af-action-decide-${index}-${c.label}`}
                  onClick={() =>
                    void executeAf(
                      "act",
                      {
                        project: projectId,
                        run: runId,
                        op: "decide",
                        index,
                        choice: c.choiceIndex,
                      },
                      `${c.label} 결정이 전달되었습니다.`,
                    )
                  }
                >
                  <HelpCircle className="mr-1 size-3" />
                  {c.label}
                </Button>
              ))}
          </div>
        </div>
      );
    }
    return null;
  });
}

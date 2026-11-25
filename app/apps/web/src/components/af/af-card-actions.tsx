import { AfActionChoice, type AfRun, afActionChoiceKey, afActionKey } from "@codeden/contracts";
import { Check, CheckCircle2, HelpCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { AfTextDecision } from "./af-text-decision";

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
    const actionKey = afActionKey(act);
    if (!actionKey) return null;
    const actOp = act.op as string;
    const actLabel = (act.label as string) || actOp;
    const body = { project: projectId, run: runId, op: actOp, index, action_key: actionKey };
    if (actOp === "approve") {
      return (
        <Button
          key={actionKey}
          size="sm"
          variant="default"
          disabled={busy}
          data-testid={`af-action-approve-${index}`}
          className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
          onClick={() => void executeAf("act", body, "승인되었습니다.")}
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
          className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
          onClick={() => void executeAf("act", body, "규격이 승인되었습니다.")}
        >
          <CheckCircle2 className="mr-1 size-3" />
          {actLabel || "규격 승인"}
        </Button>
      );
    }
    if (actOp === "decide") {
      const choices = Array.isArray(act.choices) ? act.choices : [];
      const question = typeof act.question === "string" ? act.question : undefined;
      if (act.input === "text") {
        return (
          <AfTextDecision
            key={actionKey}
            question={question || "답변"}
            busy={busy}
            onAnswer={(text) => executeAf("act", { ...body, text }, "답변이 전달되었습니다.")}
          />
        );
      }
      return (
        <div key={actionKey} className="flex flex-col gap-1.5 w-full pt-1">
          {question && <span className="text-2xs font-medium text-foreground">{question}</span>}
          <div className="flex flex-wrap items-center gap-1">
            {choices.map((value) => {
              const choice = AfActionChoice.safeParse(value);
              if (!choice.success) return null;
              const { label } = choice.data;
              const choiceKey = afActionChoiceKey(choice.data);
              return (
                <Button
                  key={choiceKey}
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  data-testid={`af-action-decide-${index}-${label}`}
                  onClick={() =>
                    void executeAf(
                      "act",
                      { ...body, choice: label, choice_key: choiceKey },
                      `${label} 결정이 전달되었습니다.`,
                    )
                  }
                >
                  <HelpCircle className="mr-1 size-3" />
                  {label}
                </Button>
              );
            })}
          </div>
        </div>
      );
    }
    return null;
  });
}

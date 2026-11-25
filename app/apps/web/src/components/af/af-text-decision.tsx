import { useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";

export function AfTextDecision({
  question,
  busy,
  onAnswer,
}: {
  question: string;
  busy: boolean;
  onAnswer: (text: string) => Promise<boolean>;
}) {
  const id = useId();
  const [text, setText] = useState("");
  const canSubmit = !busy && text.trim().length > 0;
  return (
    <form
      className="flex w-full flex-col gap-1.5 pt-1"
      onSubmit={(event) => {
        event.preventDefault();
        if (!canSubmit) return;
        void onAnswer(text).then((ok) => {
          if (ok) setText("");
        });
      }}
    >
      <label htmlFor={id} className="text-2xs font-medium text-foreground">
        {question}
      </label>
      <Textarea
        id={id}
        value={text}
        disabled={busy}
        onChange={(event) => setText(event.target.value)}
      />
      <Button
        type="submit"
        size="sm"
        disabled={!canSubmit}
        className="self-start bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
      >
        답변 전달
      </Button>
    </form>
  );
}

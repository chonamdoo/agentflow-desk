import type { Session } from "@codeden/contracts";
import { Check, Send } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useSessionLookup } from "@/lib/queries";
import { lastFinishedAnswer, useTellPm } from "@/lib/tell-pm";
import type { TranscriptState } from "@/lib/transcript/reducer";

export function SideChatTellPm({
  session,
  transcript,
}: {
  session: Session;
  transcript: TranscriptState;
}) {
  const { t } = useI18n();
  const pm = useTellPm(session);
  const { session: parent, loading } = useSessionLookup(
    session.forkedFrom?.sessionId ?? session.id,
  );
  const answer = lastFinishedAnswer(transcript);
  if (!pm.available || loading || !answer) return null;
  if (pm.hasTold(answer.id)) {
    return (
      <Button variant="ghost" size="sm" onClick={pm.openPm}>
        <Check aria-hidden="true" />
        {t("tellPm.toldOpen")}
      </Button>
    );
  }
  return (
    <Button
      variant="outline"
      size="sm"
      pending={pm.pending}
      disabled={pm.pending}
      onClick={() =>
        pm.tell({
          kind: "note",
          about: parent ?? session,
          answer: answer.text,
          answerId: answer.id,
        })
      }
    >
      <Send aria-hidden="true" />
      {t("tellPm.note")}
    </Button>
  );
}

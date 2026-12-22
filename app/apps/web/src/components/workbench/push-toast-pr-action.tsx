import { useLayoutStore } from "@/stores/layout";
import { useSessionPullRequest } from "./session-pr";

export function PushToastPrAction({ sessionId }: { sessionId: string }) {
  const pr = useSessionPullRequest(sessionId);
  const openTab = useLayoutStore((s) => s.openRightTab);
  if (!pr) return null;
  return (
    <button type="button" data-button data-action onClick={() => openTab("github")}>
      View PR #{pr.number}
    </button>
  );
}

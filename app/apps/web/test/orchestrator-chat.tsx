import { ProjectlessNewSessionPage } from "@/routes/new-session";
import { ORCHESTRATOR_TODO_DRAFT, OrchestratorChatView, SessionPage } from "@/routes/session";
import { useRoleSession } from "@/components/orchestration/role-chat";

export const TODO_DRAFT = ORCHESTRATOR_TODO_DRAFT;

export function OrchestratorChat() {
  const session = useRoleSession("orchestrator", null);
  if (session) {
    return <SessionPage sessionId={session.id} />;
  }
  return <ProjectlessNewSessionPage />;
}

export { OrchestratorChatView };

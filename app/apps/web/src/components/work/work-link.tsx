import { Link } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { useSession } from "@/lib/queries";
import { useLayoutStore } from "@/stores/layout";

interface WorkLinkProps {
  className?: string;
  children: ReactNode;
  "aria-label"?: string;
  "data-testid"?: string;
}

export function WorkSessionLink({ sessionId, ...props }: WorkLinkProps & { sessionId: string }) {
  const leave = useLayoutStore((s) => s.leaveForWorkSession);
  return <Link to="/sessions/$sessionId" params={{ sessionId }} onClick={leave} {...props} />;
}

export function PmChatLink({
  projectId,
  ownerId,
  ...props
}: WorkLinkProps & { projectId: string; ownerId: string }) {
  const leave = useLayoutStore((s) => s.leaveForWorkSession);
  const archived = useSession(ownerId)?.archivedAt;
  if (archived) return <WorkSessionLink sessionId={ownerId} {...props} />;
  return <Link to="/projects/$projectId/pm" params={{ projectId }} onClick={leave} {...props} />;
}

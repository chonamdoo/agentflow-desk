import { Link } from "@tanstack/react-router";
import type { ReactNode } from "react";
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

export function PmChatLink({ projectId, ...props }: WorkLinkProps & { projectId: string }) {
  const leave = useLayoutStore((s) => s.leaveForWorkSession);
  return <Link to="/projects/$projectId/pm" params={{ projectId }} onClick={leave} {...props} />;
}

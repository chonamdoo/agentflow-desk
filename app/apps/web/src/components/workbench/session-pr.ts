import type { GitHubPrRef } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useClient } from "@/lib/api";
import { isActivePr } from "@/lib/pull-request";
import { useProject, useSession } from "@/lib/queries";

export function useSessionPullRequest(sessionId: string): GitHubPrRef | null {
  const client = useClient();
  const session = useSession(sessionId);
  const project = useProject(session?.projectId);
  const { data } = useQuery({
    queryKey: ["github", "session", sessionId],
    queryFn: () => client.github.session(sessionId),
    enabled: project?.kind === "github" && session?.role === "agent",
    refetchInterval: 30_000,
  });
  const pr: GitHubPrRef | null = data?.pr
    ? { number: data.pr.number, url: data.pr.url, state: data.pr.state, title: data.pr.title }
    : (session?.pr ?? null);
  return isActivePr(pr) ? pr : null;
}

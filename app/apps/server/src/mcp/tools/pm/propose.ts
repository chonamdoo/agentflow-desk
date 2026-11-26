import { randomUUID } from "node:crypto";
import { ProviderId, ReasoningEffort, StartSessionRequest, WorkKey } from "@codeden/contracts";
import { z } from "zod";
import { defineTool } from "../../define";
import { projectFor } from "../shared/helpers";
import { describeProviderParam, fallbackProvider } from "../shared/provider-choices";

/** `propose_code` (CONTRACTS.md §18.4): start a permanently read-only unscoped proposal session. */
export const proposeCode = defineTool({
  name: "propose_code",
  description:
    "Start a permanently read-only, unscoped code-proposal session on the project's leader repository root. Creates no af run, ledger, card, or git worktree, makes zero af calls, and accepts unscoped providers (such as agy) as well as claude and codex. Requires a user-provenance turn; non-user turns return needs_human.",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  describeInput: describeProviderParam(
    "provider",
    "Leave it out to use the project's default provider when it is ready, else the default provider for agents in Settings.",
    "Unscoped providers such as agy are accepted alongside claude and codex, provided they support read-only mode.",
  ),
  input: z.object({
    prompt: z
      .string()
      .min(1)
      .max(50_000)
      .describe("The read-only analysis or code-proposal brief for the session"),
    purpose: z.string().trim().min(1).max(300),
    title: z.string().trim().min(1).max(200).optional(),
    workKey: WorkKey.optional(),
    scope: z
      .object({ paths: z.array(z.string()).optional(), area: z.string().optional() })
      .optional(),
    provider: z.union([z.literal("auto"), ProviderId]).optional(),
    model: z.string().min(1).optional(),
    effort: ReasoningEffort.optional(),
  }),
  handler: async (input, { services, projectId, sessionId }) => {
    const perm = services.orchestration.canPmStartCard(sessionId);
    if (!perm.ok) {
      return {
        status: "needs_human" as const,
        reason: perm.reason,
        provenance: perm.provenance,
        turnNo: perm.turnNo,
        message: "사람의 확인이 필요하다 (needs_human)",
      };
    }
    const project = projectFor(services, projectId);
    const named = input.provider === "auto" ? undefined : input.provider;
    const provider = named ?? (await fallbackProvider(services, project));
    const req = StartSessionRequest.parse({
      projectId,
      role: "agent",
      provider,
      model: input.model,
      effort: input.effort,
      autonomy: "read_only",
      workspace: { mode: "repo_root" },
      purpose: input.purpose,
      workKey: input.workKey ?? `request:proposal-${randomUUID().slice(0, 8)}`,
      scope: input.scope,
      title: input.title,
      startedBy: { kind: "pm", id: sessionId ?? undefined },
      parentSessionId: sessionId ?? undefined,
      input: { text: input.prompt, from: "pm" },
    });
    const result = await services.sessions.start(req, { lockedReadOnly: true });
    if (result.status !== "started") {
      return result;
    }
    return {
      status: "started" as const,
      sessionId: result.sessionId,
      readOnly: true as const,
      scope: "session_unscoped" as const,
    };
  },
});

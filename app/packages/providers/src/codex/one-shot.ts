import { tmpdir } from "node:os";
import { ProviderSessionError } from "../adapter";
import type { ResolvedCommand } from "../util/exec";
import { explicitModel } from "../util/model";
import { type OneShotRequest, oneShotSignal, type UtilityModel } from "../utility";
import { classifyCodexError, codexErrorCode, usageLimitResetsAt } from "./errors";
import { startAppServer } from "./process";
import type { ServerNotification } from "./protocol";
import type { RateLimitSnapshot, ThreadStartResponse } from "./protocol/v2";

/** Empty string = the user's configured Codex model. */
export const CODEX_UTILITY_MODEL = "";

/**
 * One-shot Codex call for the utility model: an ephemeral thread in a read-only sandbox with
 * approvals off, low reasoning effort, and no MCP servers. Returns the final agent message.
 */
export class CodexUtilityModel implements UtilityModel {
  readonly providerId = "codex";
  readonly defaultModel = CODEX_UTILITY_MODEL;

  constructor(private readonly resolveExecutable: () => ResolvedCommand | undefined) {}

  async runOneShot(request: OneShotRequest): Promise<string> {
    if (request.allowedMcpTools && request.allowedMcpTools.length > 0) {
      throw new Error(
        "capability_unavailable: utilityModel does not support allowedMcpTools; use a scoped session",
      );
    }
    const exe = this.resolveExecutable();
    if (!exe) throw new Error("Codex is not installed");
    const { signal, dispose } = oneShotSignal(request);
    if (signal.aborted) {
      dispose();
      throw signal.reason instanceof Error ? signal.reason : new Error("Aborted");
    }
    let finish: (text: string) => void = () => {};
    let fail: (error: Error) => void = () => {};
    const done = new Promise<string>((resolve, reject) => {
      finish = resolve;
      fail = reject;
    });
    let threadId: string | undefined;
    let last = "";
    let lastRateLimits: RateLimitSnapshot | undefined;
    const onNotification = (n: ServerNotification) => {
      if (n.method === "account/rateLimits/updated") {
        lastRateLimits = n.params.rateLimits;
      } else if (
        n.method === "item/completed" &&
        n.params.item.type === "agentMessage" &&
        n.params.threadId === threadId
      ) {
        last = n.params.item.text;
      } else if (n.method === "turn/completed" && n.params.threadId === threadId) {
        if (n.params.turn.status === "completed") {
          finish(last.trim());
        } else {
          const err = n.params.turn.error;
          const kind = classifyCodexError(err?.codexErrorInfo);
          const code = codexErrorCode(err?.codexErrorInfo) ?? "utility_turn_failed";
          const retryAt = kind === "usage_limit" ? usageLimitResetsAt(lastRateLimits) : undefined;
          fail(
            new ProviderSessionError(
              code,
              err?.message ?? `Utility turn ${n.params.turn.status}`,
              kind,
              retryAt,
            ),
          );
        }
      }
    };
    const { rpc } = await startAppServer(
      exe,
      {
        onNotification,
        onRequest: async () => ({ decision: "decline" }),
        onExit: (code) => fail(new Error(`codex app-server exited (code ${code ?? "unknown"})`)),
      },
      { cwd: tmpdir(), ...(request.env ? { env: request.env } : {}) },
    );
    const onAbort = () =>
      fail(signal.reason instanceof Error ? signal.reason : new Error("Aborted"));
    if (signal.aborted) {
      rpc.close();
      dispose();
      throw signal.reason instanceof Error ? signal.reason : new Error("Aborted");
    }
    signal.addEventListener("abort", onAbort, { once: true });
    try {
      const model = explicitModel(request.model ?? CODEX_UTILITY_MODEL);
      const thread = await rpc.request<ThreadStartResponse>("thread/start", {
        cwd: tmpdir(),
        ephemeral: true,
        approvalPolicy: "never",
        sandbox: "read-only",
        ...(model ? { model } : {}),
        config: { mcp_servers: {} },
        ...(request.system ? { baseInstructions: request.system } : {}),
      });
      threadId = thread.thread.id;
      await rpc.request("turn/start", {
        threadId,
        input: [{ type: "text", text: request.prompt, text_elements: [] }],
        effort: "low",
      });
      return await done;
    } finally {
      signal.removeEventListener("abort", onAbort);
      dispose();
      rpc.close();
    }
  }
}

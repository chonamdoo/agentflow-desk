import { Settings } from "@codeden/contracts";
import { ClaudePolicy } from "@codeden/providers";
import { describe, expect, it } from "vitest";
import { type OneShotPort, ProviderUtilityService } from "../../src/services/utility";
import { sampleSession } from "../helpers";
import { withRoles } from "../support/role-env";

describe("role session autonomy", () => {
  it(
    "creates new PM and orchestrator sessions with read_only autonomy",
    withRoles(async ({ roles }) => {
      const pm = await roles.ensure("pm", "p1");
      const orchestrator = await roles.ensure("orchestrator", null);

      expect(pm.autonomy).toBe("read_only");
      expect(orchestrator.autonomy).toBe("read_only");
    }),
  );

  it(
    "upgrades existing supervised PM and orchestrator sessions to read_only in ensure() and findLive()",
    withRoles(async ({ roles, repo, settle, connected }) => {
      const pm = await roles.ensure("pm", "p1");
      settle(pm.id, "idle");
      repo.update(pm.id, (s) => ({ ...s, autonomy: "supervised" }));
      expect(repo.get(pm.id).autonomy).toBe("supervised");

      const livePm = roles.findLive("pm", "p1");
      expect(livePm?.autonomy).toBe("read_only");
      expect(repo.get(pm.id).autonomy).toBe("read_only");

      const orchestrator = await roles.ensure("orchestrator", null);
      settle(orchestrator.id, "stopped");
      connected(false);
      repo.update(orchestrator.id, (s) => ({ ...s, autonomy: "supervised" }));
      expect(repo.get(orchestrator.id).autonomy).toBe("supervised");

      const ensuredOrch = await roles.ensure("orchestrator", null);
      expect(ensuredOrch.id).toBe(orchestrator.id);
      expect(ensuredOrch.autonomy).toBe("read_only");
      expect(repo.get(orchestrator.id).autonomy).toBe("read_only");
    }),
  );

  it("allows read-only inspection commands without approval while denying edits in ClaudePolicy", () => {
    const policy = new ClaudePolicy("read_only", { cwd: "/repo", extraRoots: [] }, true);

    expect(policy.denial("Bash", { command: "git ls-files" })).toBeUndefined();
    expect(policy.gate("Bash", { command: "git ls-files" })).toEqual({ ask: false });
    expect(policy.denial("Bash", { command: "ls -la" })).toBeUndefined();
    expect(policy.gate("Bash", { command: "ls -la" })).toEqual({ ask: false });
    expect(policy.denial("Edit", { file_path: "/repo/src/index.ts" })).toContain("read-only");
    expect(policy.denial("Write", { file_path: "/repo/src/index.ts" })).toContain("read-only");
  });

  it("instructs sessionTitle to match the request language and avoid English meta-descriptions", async () => {
    let capturedSystem = "";
    const port: OneShotPort = {
      available: () => ["claude"],
      oneShot: async (_providerId, req) => {
        capturedSystem = req.system ?? "";
        return "새 대화";
      },
    };
    const svc = new ProviderUtilityService({
      settings: () => Settings.parse({}),
      oneShot: port,
    });

    const title = await svc.sessionTitle({
      session: sampleSession,
      finalMessage: null,
      firstMessage: "ㅁㄴㅇㄹ",
    });

    expect(title).toBe("새 대화");
    expect(capturedSystem).toContain("same language as the user's request");
    expect(capturedSystem).toContain("Keyboard mash in Korean");
  });
});

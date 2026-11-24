import type { FactoryItem } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { createFactoryEnv, type FactoryEnv } from "./support/factory-env";

let env: FactoryEnv;
afterEach(() => env?.close());

function reviewItem(): FactoryItem {
  return env.factory.data.createItem({
    projectId: env.project.id,
    workKey: "issue:650",
    title: "Fix detached SHA review",
    summary: "Pin reviewer worktree to PR head SHA",
    source: "issue",
    stage: "backlog",
    type: "bug",
    acceptanceCriteria: ["Reviewer runs on pinned detachedSha"],
    issue: { number: 650, url: "https://github.com/acme/app/issues/650", title: "Detached SHA" },
  });
}

describe("F-24 reviewer detachedSha wiring", () => {
  it("passes detachedSha without branch/baseRef when PR headSha is present, and falls back to headBranch when absent", async () => {
    env = createFactoryEnv();
    const sessions = env.factory.ctx.sessions;
    const item = reviewItem();
    const headSha = "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2";

    await sessions.startReviewer(
      item,
      "Ship cleanly",
      { provider: "codex", model: null },
      null,
      { headBranch: "feat/x", baseBranch: "main", headSha },
      false,
    );
    await sessions.startReviewer(
      item,
      "Ship cleanly",
      { provider: "codex", model: null },
      null,
      { headBranch: "feat/x", baseBranch: "main", headSha: null },
      false,
    );

    expect(env.starts).toHaveLength(2);
    expect(env.starts[0]?.workspace).toEqual({
      mode: "worktree",
      detachedSha: headSha,
      fetch: true,
    });
    expect(env.starts[1]?.workspace).toMatchObject({
      mode: "worktree",
      baseRef: "origin/feat/x",
      fetch: true,
    });
    expect(env.starts[1]?.workspace?.detachedSha).toBeUndefined();
  });
});

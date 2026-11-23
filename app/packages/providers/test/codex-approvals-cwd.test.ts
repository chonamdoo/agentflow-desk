import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentEvent, AutonomyLevel } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { ApprovalBroker } from "../src/approvals";
import type { ApprovalContext } from "../src/codex/approval-context";
import { handleServerRequest } from "../src/codex/approvals";
import type { ServerRequest } from "../src/codex/protocol";

const dirs: string[] = [];

function tempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  dirs.push(dir);
  return dir;
}

afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

async function runApproval(
  req: ServerRequest,
  autonomy: AutonomyLevel,
  cwd: string,
  codedenHome?: string,
) {
  const events: AgentEvent[] = [];
  const broker = new ApprovalBroker((e) => events.push(e));
  let asked = false;
  const riskCtx = { cwd, codedenHome, tempRoots: [] };
  const originalCwd = riskCtx.cwd;
  const ac: ApprovalContext = {
    broker,
    risk: riskCtx,
    autonomy: () => autonomy,
    ctx: () => ({ threadId: "t1", turnId: "u1" }),
    filePaths: () => undefined,
  };
  const promise = handleServerRequest(req, ac);
  const open = events.find((e) => e.type === "item.started" && e.item.kind === "approval_request");
  if (open && open.type === "item.started" && open.item.kind === "approval_request") {
    asked = true;
    broker.respond(open.item.requestId, { kind: "approval", decision: "deny" });
  }
  const result = await promise;
  expect(ac.risk.cwd).toBe(originalCwd);
  return { asked, result, events };
}

function cmdReq(command: string, cwd: string | null | undefined): ServerRequest {
  return {
    id: 1,
    method: "item/commandExecution/requestApproval",
    params: {
      kind: "command",
      threadId: "ct1",
      turnId: "tu1",
      itemId: "it1",
      startedAtMs: 0,
      environmentId: null,
      command,
      cwd: cwd as string | null,
      commandActions: [
        {
          type: "read",
          command,
          name: command.split(" ").at(-1) ?? "",
          path: command.split(" ").at(-1) ?? "",
        },
      ],
    },
  };
}

function permReq(cwd: string, write: string[], read: string[] = []): ServerRequest {
  return {
    id: 2,
    method: "item/permissions/requestApproval",
    params: {
      threadId: "ct1",
      turnId: "tu1",
      itemId: "it2",
      environmentId: null,
      startedAtMs: 0,
      cwd,
      reason: "workspace edit",
      permissions: {
        fileSystem: { read, write },
        network: null,
      },
    },
  };
}

describe("Codex approval classifier p.cwd propagation and escape guard (#589)", () => {
  it("codex commandExecution resolves relative path against request cwd inside worktree", async () => {
    const root = tempDir("codex-cwd-wt-");
    const sub = join(root, "packages", "core");
    const shared = join(root, "packages", "shared");
    mkdirSync(sub, { recursive: true });
    mkdirSync(shared, { recursive: true });
    writeFileSync(join(shared, "file.txt"), "ok\n");

    const { asked, result } = await runApproval(cmdReq("rm ../shared/file.txt", sub), "auto", root);
    expect(asked).toBe(false);
    expect(result).toEqual({ decision: "accept" });
  });

  it("codex commandExecution still asks when relative path from subdir escapes worktree or hits codedenHome", async () => {
    const base = tempDir("codex-cwd-esc-");
    const root = join(base, "wt");
    const sub = join(root, "sub");
    const codedenHome = join(base, "codeden-home");
    mkdirSync(sub, { recursive: true });
    mkdirSync(codedenHome, { recursive: true });
    writeFileSync(join(codedenHome, "install.token"), "tok");

    const escaped = await runApproval(
      cmdReq("rm ../../outside.txt", sub),
      "full",
      root,
      codedenHome,
    );
    expect(escaped.asked).toBe(true);

    const cred = await runApproval(
      cmdReq("cat ../../codeden-home/install.token", sub),
      "full",
      root,
      codedenHome,
    );
    expect(cred.asked).toBe(true);
  });

  it("codex refuses/asks when request cwd itself is outside worktree or symlinked outside", async () => {
    const base = tempDir("codex-cwd-sym-");
    const root = join(base, "wt");
    const outside = join(base, "outside");
    const codedenHome = join(base, "codeden-home");
    mkdirSync(root, { recursive: true });
    mkdirSync(outside, { recursive: true });
    mkdirSync(codedenHome, { recursive: true });
    writeFileSync(join(codedenHome, "install.token"), "tok");
    const symEscape = join(root, "escape-link");
    symlinkSync(outside, symEscape);

    const outsideCwd = await runApproval(
      cmdReq("cat local.txt", outside),
      "full",
      root,
      codedenHome,
    );
    expect(outsideCwd.asked).toBe(true);

    const relativeCwd = await runApproval(
      cmdReq("cat local.txt", "sub"),
      "full",
      root,
      codedenHome,
    );
    expect(relativeCwd.asked).toBe(true);

    const symlinkCwd = await runApproval(
      cmdReq("cat local.txt", symEscape),
      "full",
      root,
      codedenHome,
    );
    expect(symlinkCwd.asked).toBe(true);

    const homeCwd = await runApproval(
      cmdReq("cat install.token", codedenHome),
      "full",
      root,
      codedenHome,
    );
    expect(homeCwd.asked).toBe(true);
  });

  it("codex permissions requestApproval resolves relative paths against request cwd", async () => {
    const base = tempDir("codex-perm-cwd-");
    const root = join(base, "wt");
    const sub = join(root, "apps", "web");
    mkdirSync(sub, { recursive: true });

    const inside = await runApproval(permReq(sub, ["../shared/out.ts"]), "full", root);
    expect(inside.asked).toBe(false);
    expect(inside.result).toMatchObject({
      permissions: { fileSystem: { write: ["../shared/out.ts"] } },
    });

    const escaped = await runApproval(permReq(sub, ["../../../outside.ts"]), "full", root);
    expect(escaped.asked).toBe(true);

    const outside = join(base, "outside");
    mkdirSync(outside, { recursive: true });
    const symEscape = join(root, "perm-escape");
    symlinkSync(outside, symEscape);
    const symlinkPerm = await runApproval(permReq(symEscape, ["local.ts"]), "full", root);
    expect(symlinkPerm.asked).toBe(true);
  });

  it("refuses intra-worktree symlink pointing back to root when relative path escapes worktree", async () => {
    const base = tempDir("codex-cwd-intra-");
    const root = join(base, "wt");
    const deep = join(root, "a", "b", "c");
    const codedenHome = join(base, "codeden-home");
    mkdirSync(deep, { recursive: true });
    mkdirSync(codedenHome, { recursive: true });
    writeFileSync(join(codedenHome, "install.token"), "tok");
    const rootLink = join(deep, "rootlink");
    symlinkSync(root, rootLink);

    const cmdCred = await runApproval(
      cmdReq("cat ../codeden-home/install.token", rootLink),
      "full",
      root,
      codedenHome,
    );
    expect(cmdCred.asked).toBe(true);

    const cmdEsc = await runApproval(cmdReq("rm ../outside.txt", rootLink), "auto", root);
    expect(cmdEsc.asked).toBe(true);

    const permEsc = await runApproval(permReq(rootLink, ["../outside.ts"]), "full", root);
    expect(permEsc.asked).toBe(true);
  });

  it("refuses dangling symlink or symlink loop escaping worktree in commandExecution and permissions", async () => {
    const base = tempDir("codex-cwd-dangling-");
    const root = join(base, "wt");
    const outside = join(base, "outside");
    const codedenHome = join(base, "codeden-home");
    mkdirSync(root, { recursive: true });
    mkdirSync(codedenHome, { recursive: true });
    const danglingLink = join(root, "outlink");
    symlinkSync(join(outside, "future"), danglingLink);

    const danglingCmd = await runApproval(
      cmdReq("cat local.txt", danglingLink),
      "full",
      root,
      codedenHome,
    );
    expect(danglingCmd.asked).toBe(true);

    const danglingPerm = await runApproval(permReq(danglingLink, ["file.txt"]), "full", root);
    expect(danglingPerm.asked).toBe(true);

    const relDangling = join(root, "rel-cred-link");
    symlinkSync("../codeden-home/future.token", relDangling);
    const relDanglingPerm = await runApproval(
      permReq(relDangling, ["file.txt"]),
      "full",
      root,
      codedenHome,
    );
    expect(relDanglingPerm.asked).toBe(true);

    const loopA = join(root, "loop-a");
    const loopB = join(root, "loop-b");
    symlinkSync(loopB, loopA);
    symlinkSync(loopA, loopB);
    const loopCmd = await runApproval(cmdReq("cat local.txt", loopA), "full", root);
    expect(loopCmd.asked).toBe(true);
  });

  it("resolves symlinks before collapsing .. segments in /wt/x/..", async () => {
    const base = tempDir("codex-cwd-dotdot-");
    const root = join(base, "wt");
    const outsideLogs = join(base, "outside", "logs");
    const codedenLogs = join(base, "codeden-home", "logs");
    const codedenHome = join(base, "codeden-home");
    mkdirSync(root, { recursive: true });
    mkdirSync(outsideLogs, { recursive: true });
    mkdirSync(codedenLogs, { recursive: true });
    writeFileSync(join(codedenHome, "install.token"), "tok");
    symlinkSync(outsideLogs, join(root, "x"));
    symlinkSync(codedenLogs, join(root, "h"));

    const cmdEsc = await runApproval(
      cmdReq("cat local.txt", `${join(root, "x")}/..`),
      "full",
      root,
      codedenHome,
    );
    expect(cmdEsc.asked).toBe(true);

    const permEsc = await runApproval(permReq(`${join(root, "x")}/..`, ["local.ts"]), "full", root);
    expect(permEsc.asked).toBe(true);

    const cmdCred = await runApproval(
      cmdReq("cat install.token", `${join(root, "h")}/..`),
      "full",
      root,
      codedenHome,
    );
    expect(cmdCred.asked).toBe(true);
  });

  it("resolves relative dangling symlink targets against realpath of parent directory in 2-symlink chains", async () => {
    const base = tempDir("codex-cwd-chain-");
    const root = join(base, "nest", "wt");
    const deep = join(root, "p", "q");
    mkdirSync(deep, { recursive: true });
    symlinkSync(root, join(deep, "x"));
    symlinkSync("../../outside/future", join(root, "d"));

    const targetCwd = join(deep, "x", "d");
    const cmdEsc = await runApproval(cmdReq("cat local.txt", targetCwd), "full", root);
    expect(cmdEsc.asked).toBe(true);

    const permEsc = await runApproval(permReq(targetCwd, ["file.txt"]), "full", root);
    expect(permEsc.asked).toBe(true);
  });
});

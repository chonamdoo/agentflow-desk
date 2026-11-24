import {
  chmodSync,
  existsSync,
  linkSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import {
  ArchiveSessionResponse,
  type EverydayLens,
  PromoteSessionResponse,
  type RunnerCommand,
  type Session,
  StartSessionResponse,
} from "@codeden/contracts";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { AfCall } from "../src/af/routes-table";
import {
  buildEverydaySystemPrompt,
  everydayWorkspaceDir,
} from "../src/services/everyday/everyday-studio";
import { runTool } from "../src/services/exec";
import type { GitBroker } from "../src/services/git-broker";
import { sameRealPath } from "../src/services/projects/detect";
import { createEmptyAfInvoker, type Harness, startHarness, waitUntil } from "./support/harness";

const SETTLED = new Set(["idle", "failed", "stopped", "completed", "interrupted"]);

const ALL_LENSES: readonly EverydayLens[] = [
  "free_brainstorm",
  "devils_advocate",
  "decision_2x2",
  "writing_planning",
  "life_career_ops",
];

describe("everyday / non-dev ideation studio", () => {
  let h: Harness;
  let blockGit = false;
  const gitSpawns: Array<{ command: string; args: string[] }> = [];
  const afWriteCalls: AfCall[] = [];
  const runnerCommands: RunnerCommand[] = [];

  const settled = (id: string): Promise<Session> =>
    waitUntil(() => {
      const s = h.server.services.sessionRepo.get(id);
      return SETTLED.has(s.status) && !h.server.services.sessions.launching.has(id) ? s : undefined;
    });

  beforeAll(async () => {
    const failingGitBroker: GitBroker = {
      cloneUrl: () => {
        if (blockGit) throw new Error("git must never run in everyday mode");
        return Promise.resolve(null);
      },
      credentialFor: () => {
        if (blockGit) throw new Error("git must never run in everyday mode");
        return Promise.resolve(undefined);
      },
      credentialForProject: () => {
        if (blockGit) throw new Error("git must never run in everyday mode");
        return Promise.resolve(undefined);
      },
    };

    const baseInvoker = createEmptyAfInvoker("/tmp/everyday-test-state");
    h = await startHarness({
      exec: async (command, args, opts) => {
        if (blockGit && (command === "git" || command.endsWith("/git"))) {
          gitSpawns.push({ command, args });
          throw new Error(`git must never run in everyday mode: ${command} ${args.join(" ")}`);
        }
        return runTool(command, args, opts);
      },
      gitBroker: failingGitBroker,
      afInvoker: {
        resolveStateRoot: async () => "/tmp/everyday-test-state",
        af: async (call) => {
          if (call.kind === "write") {
            afWriteCalls.push(call);
            if (call.argv[0] === "project" && call.argv[1] === "add") {
              const targetPath = call.argv.at(-1) ?? "/tmp/new-local-repo";
              return {
                code: 0,
                stdout: `${JSON.stringify({
                  project: { id: "proj-everyday-123", path: targetPath },
                  added: true,
                  kit: { action: "installed", version: "1.0.0", capabilities: [] },
                })}\n`,
                stderr: "",
                timedOut: false,
              };
            }
          }
          return typeof baseInvoker === "function" ? baseInvoker(call) : baseInvoker.af(call);
        },
      },
    });

    const runner = h.server.runner;
    if (!runner) throw new Error("expected test harness runner");
    const origRequest = runner.request.bind(runner);
    vi.spyOn(runner, "request").mockImplementation((cmd, timeoutMs) => {
      runnerCommands.push(cmd);
      if (
        blockGit &&
        (cmd.name === "workspace.prepare" ||
          cmd.name === "workspace.remove" ||
          cmd.name.startsWith("git.") ||
          cmd.name.startsWith("checkpoint."))
      ) {
        throw new Error(`git/worktree runner command forbidden in everyday mode: ${cmd.name}`);
      }
      return origRequest(cmd, timeoutMs);
    });
  });

  afterAll(async () => {
    blockGit = false;
    await h?.close();
  });

  it("runs full everyday lifecycle with zero git spawns, isolated cwd, GIT_CEILING_DIRECTORIES, and lens framing", async () => {
    blockGit = true;
    gitSpawns.length = 0;
    runnerCommands.length = 0;

    try {
      const startRes = await h.api("POST", "/sessions", {
        projectId: null,
        role: "agent",
        sessionMode: "ideation",
        lens: "devils_advocate",
        provider: "fake",
        title: "Pricing Strategy Stress Test",
        input: { text: "Should we switch from usage-based to flat-tier pricing?" },
      });
      expect(startRes.status).toBe(200);
      const started = StartSessionResponse.parse(startRes.body);
      expect(started.status).toBe("started");
      if (started.status !== "started") return;
      const id = started.sessionId;

      const session = await settled(id);
      expect(session.status).toBe("idle");
      expect(session.projectId).toBeNull();
      expect(session.sessionMode).toBe("ideation");
      expect(session.lens).toBe("devils_advocate");
      expect(session.worktreePath).toBeNull();
      expect(session.branch).toBeNull();
      expect(session.checks).toBeNull();
      expect(["read_only", "supervised"]).toContain(session.autonomy);

      const serverHome = h.server.services.paths.home;
      const expectedDir = everydayWorkspaceDir(serverHome);
      expect(sameRealPath(session.cwd, expectedDir)).toBe(true);
      if (process.platform !== "win32") {
        expect(statSync(expectedDir).mode & 0o777).toBe(0o700);
      }

      const detail = await h.detail(id);
      expect(detail.startMeta?.workspaceMode).toBe("none");
      expect(detail.startMeta?.sessionMode).toBe("ideation");
      expect(detail.startMeta?.lens).toBe("devils_advocate");

      const startCmd = runnerCommands.find(
        (cmd): cmd is Extract<RunnerCommand, { name: "session.start" }> =>
          cmd.name === "session.start" && cmd.sessionId === id,
      );
      expect(startCmd).toBeDefined();
      expect(startCmd?.checkpoints).toBe(false);
      expect(sameRealPath(startCmd?.options.cwd ?? "", expectedDir)).toBe(true);
      expect(startCmd?.options.env?.GIT_CEILING_DIRECTORIES).toBe(serverHome);
      expect(startCmd?.options.systemPrompt).toContain("Everyday Thinking Studio");
      expect(startCmd?.options.systemPrompt).toContain("Devil's Advocate");
      expect(startCmd?.options.systemPrompt).not.toContain("git worktree");
      expect(startCmd?.options.systemPrompt).not.toContain("create_pull_request");

      const sendRes = await h.api("POST", `/sessions/${id}/messages`, {
        input: { text: "What hidden assumptions break if enterprise churn spikes?" },
        whenBusy: "queue",
      });
      expect(sendRes.status).toBe(200);
      await settled(id);

      const slowSend = await h.api("POST", `/sessions/${id}/messages`, {
        input: { text: "slow: analyze enterprise retention risk" },
        whenBusy: "queue",
      });
      expect(slowSend.status).toBe(200);
      await waitUntil(() =>
        h.server.services.sessionRepo.get(id).status === "running" ? true : undefined,
      );
      const steerRes = await h.api("POST", `/sessions/${id}/steer`, {
        input: { text: "Focus specifically on annual contracts." },
      });
      expect(steerRes.status).toBe(200);
      await settled(id);

      const snapRes = await h.api("GET", `/sessions/${id}/snapshot?turns=20`);
      expect(snapRes.status).toBe(200);

      const listEveryday = await h.api("GET", "/sessions?sessionMode=general,ideation,doc");
      expect(listEveryday.status).toBe(200);
      const everydaySessions = listEveryday.body as Session[];
      expect(everydaySessions.some((s) => s.id === id)).toBe(true);
      expect(everydaySessions.every((s) => s.sessionMode !== "code")).toBe(true);

      const listCode = await h.api("GET", "/sessions?sessionMode=code");
      expect(listCode.status).toBe(200);
      expect((listCode.body as Session[]).some((s) => s.id === id)).toBe(false);

      const noteRes = await h.api("POST", `/sessions/${id}/promote`, {
        target: "note",
        title: "Pricing Stress Test",
      });
      expect(noteRes.status).toBe(200);
      const note = PromoteSessionResponse.parse(noteRes.body);
      expect(note.target).toBe("note");
      if (note.target === "note") {
        expect(sameRealPath(dirname(note.path), join(expectedDir, "notes"))).toBe(true);
        expect(existsSync(note.path)).toBe(true);
        expect(readFileSync(note.path, "utf8")).toContain("Pricing Stress Test");
        if (process.platform !== "win32") {
          expect(statSync(note.path).mode & 0o777).toBe(0o600);
        }
      }

      const prdRes = await h.api("POST", `/sessions/${id}/promote`, {
        target: "prd",
        title: "Flat Tier Pricing Migration",
      });
      expect(prdRes.status).toBe(200);
      const prd = PromoteSessionResponse.parse(prdRes.body);
      expect(prd.target).toBe("prd");
      if (prd.target === "prd") {
        expect(sameRealPath(dirname(prd.path), join(expectedDir, "prds"))).toBe(true);
        expect(existsSync(prd.path)).toBe(true);
        expect(prd.markdown).toContain("## Problem");
        expect(prd.markdown).toContain("## Non-Goals");
        expect(prd.markdown).toContain("## Constraints");
        expect(prd.markdown).toContain("## Proposal & Acceptance Criteria");
        expect(prd.markdown).toContain("## Open Questions");
      }

      const archiveRes = await h.api("POST", `/sessions/${id}/archive`, {});
      expect(archiveRes.status).toBe(200);
      const archived = ArchiveSessionResponse.parse(archiveRes.body);
      expect(archived.session.archivedAt).not.toBeNull();
      expect(archived.worktree).toEqual({ status: "none", message: null });

      expect(gitSpawns).toEqual([]);
      expect(
        runnerCommands.filter(
          (c) =>
            c.name === "workspace.prepare" ||
            c.name === "workspace.remove" ||
            c.name.startsWith("git.") ||
            c.name.startsWith("checkpoint."),
        ),
      ).toEqual([]);
    } finally {
      blockGit = false;
    }
  });

  it("preserves 400 project_required for code and pm sessions and rejects lens on code sessions", async () => {
    const codeNoProject = await h.api("POST", "/sessions", {
      projectId: null,
      role: "agent",
      provider: "fake",
      input: { text: "Fix bug" },
    });
    expect(codeNoProject.status).toBe(400);
    expect((codeNoProject.body as { error: { code: string } }).error.code).toBe("project_required");

    const pmNoProject = await h.api("POST", "/sessions", {
      projectId: null,
      role: "pm",
      provider: "fake",
      input: { text: "Check status" },
    });
    expect(pmNoProject.status).toBe(400);
    expect((pmNoProject.body as { error: { code: string } }).error.code).toBe("project_required");

    const codeWithLens = await h.api("POST", "/sessions", {
      projectId: h.projectId,
      role: "agent",
      sessionMode: "code",
      lens: "free_brainstorm",
      provider: "fake",
      input: { text: "Refactor" },
    });
    expect(codeWithLens.status).toBe(400);
    expect((codeWithLens.body as { error: { code: string } }).error.code).toBe(
      "invalid_session_mode",
    );

    const codeWithWorkspaceNone = await h.api("POST", "/sessions", {
      projectId: h.projectId,
      role: "agent",
      sessionMode: "code",
      workspace: { mode: "none" },
      provider: "fake",
      input: { text: "Refactor" },
    });
    expect(codeWithWorkspaceNone.status).toBe(400);
    expect((codeWithWorkspaceNone.body as { error: { code: string } }).error.code).toBe(
      "invalid_session_mode",
    );
  });

  it("rejects af_run, afScope, worktree, untilChecksPass, projectId, and non-agent role in everyday mode", async () => {
    const cases: Array<[string, Record<string, unknown>, string]> = [
      [
        "af_run",
        { projectId: null, sessionMode: "ideation", af_run: "run-123", provider: "fake" },
        "invalid_session_mode",
      ],
      [
        "afScope",
        {
          projectId: null,
          sessionMode: "ideation",
          afScope: { role: "pm", project: "p1", statusFile: "/tmp/af-status.json" },
          provider: "fake",
        },
        "invalid_session_mode",
      ],
      [
        "worktree",
        {
          projectId: null,
          sessionMode: "ideation",
          workspace: { mode: "worktree" },
          provider: "fake",
        },
        "worktree_unsupported_in_everyday_mode",
      ],
      [
        "untilChecksPass",
        {
          projectId: null,
          sessionMode: "general",
          untilChecksPass: true,
          provider: "fake",
        },
        "checks_unsupported_in_everyday_mode",
      ],
      [
        "non-null projectId",
        {
          projectId: h.projectId,
          sessionMode: "doc",
          provider: "fake",
        },
        "invalid_session_mode",
      ],
      [
        "existing workspace",
        {
          projectId: null,
          sessionMode: "ideation",
          workspace: { mode: "existing", path: "/tmp" },
          provider: "fake",
        },
        "invalid_session_mode",
      ],
      [
        "pm role",
        {
          projectId: null,
          role: "pm",
          sessionMode: "general",
          provider: "fake",
        },
        "invalid_session_mode",
      ],
    ];

    for (const [label, payload, expectedCode] of cases) {
      const res = await h.api("POST", "/sessions", payload);
      expect(res.status, label).toBe(400);
      expect((res.body as { error: { code: string } }).error.code, label).toBe(expectedCode);
    }
  });

  it("returns 409 everyday_session_no_git on all git and workbench routes and blocks path traversal on promote", async () => {
    blockGit = true;
    try {
      const startRes = await h.api("POST", "/sessions", {
        projectId: null,
        role: "agent",
        sessionMode: "general",
        lens: "decision_2x2",
        provider: "fake",
        input: { text: "Compare option A vs option B" },
      });
      const started = StartSessionResponse.parse(startRes.body);
      if (started.status !== "started") throw new Error(started.status);
      const id = started.sessionId;
      await settled(id);

      const gitRoutes: Array<[string, "GET" | "POST", string, unknown?]> = [
        ["checkpoints", "GET", `/sessions/${id}/checkpoints`],
        ["diff uncommitted", "POST", `/sessions/${id}/diff`, { kind: "uncommitted" }],
        ["diff session", "POST", `/sessions/${id}/diff`, { kind: "session" }],
        ["restore", "POST", `/sessions/${id}/restore`, { index: 0 }],
        ["git status", "GET", `/sessions/${id}/git/status`],
        ["git commit", "POST", `/sessions/${id}/git/commit`, { message: "nope" }],
        ["git push", "POST", `/sessions/${id}/git/push`, {}],
        ["fork", "POST", `/sessions/${id}/fork`, {}],
        ["handoff", "POST", `/sessions/${id}/handoff`, { provider: "fake" }],
        ["review", "POST", `/sessions/${id}/review`, { provider: "fake" }],
      ];

      for (const [label, method, path, body] of gitRoutes) {
        const res = await h.api(method, path, body);
        expect(res.status, label).toBe(409);
        expect((res.body as { error: { code: string } }).error.code, label).toBe(
          "everyday_session_no_git",
        );
      }

      const badFilenames = [
        "../outside.md",
        "../../etc/passwd",
        "sub/file.md",
        "sub\\file.md",
        "/tmp/abs.md",
        ".hidden.md",
      ];
      for (const filename of badFilenames) {
        const noteRes = await h.api("POST", `/sessions/${id}/promote`, {
          target: "note",
          filename,
        });
        expect(noteRes.status, filename).toBe(400);
        expect((noteRes.body as { error: { code: string } }).error.code, filename).toBe(
          "invalid_filename",
        );
      }
      expect(existsSync(join(h.home, "outside.md"))).toBe(false);

      const notesDir = join(everydayWorkspaceDir(h.server.services.paths.home), "notes");
      mkdirSync(notesDir, { recursive: true });
      const outsideTarget = join(h.home, "symlink-escape.md");
      symlinkSync(outsideTarget, join(notesDir, "symlinked.md"));
      const symlinkRes = await h.api("POST", `/sessions/${id}/promote`, {
        target: "note",
        filename: "symlinked.md",
      });
      expect(symlinkRes.status).toBe(400);
      expect((symlinkRes.body as { error: { code: string } }).error.code).toBe("invalid_filename");
      expect(existsSync(outsideTarget)).toBe(false);

      const outsideDir = join(h.home, "outside-notes-dir");
      mkdirSync(outsideDir, { recursive: true });
      rmSync(notesDir, { recursive: true, force: true });
      symlinkSync(outsideDir, notesDir);
      try {
        const dirSymlinkRes = await h.api("POST", `/sessions/${id}/promote`, {
          target: "note",
          filename: "escaped-via-dir.md",
        });
        expect(dirSymlinkRes.status).toBe(400);
        expect((dirSymlinkRes.body as { error: { code: string } }).error.code).toBe(
          "invalid_filename",
        );
        expect(existsSync(join(outsideDir, "escaped-via-dir.md"))).toBe(false);
      } finally {
        rmSync(notesDir, { force: true });
      }

      const secretTitle = `Plan with secret ${"d".repeat(64)}`;
      const redactedRes = await h.api("POST", `/sessions/${id}/promote`, {
        target: "note",
        title: secretTitle,
        filename: "redacted-title.md",
      });
      expect(redactedRes.status).toBe(200);
      const redactedNote = PromoteSessionResponse.parse(redactedRes.body);
      expect(redactedNote.target).toBe("note");
      if (redactedNote.target === "note") {
        expect(redactedNote.markdown).toContain("[redacted]");
        expect(redactedNote.markdown).not.toContain("d".repeat(64));
      }

      if (process.platform !== "win32") {
        mkdirSync(notesDir, { recursive: true });
        const outsideHardlink = join(h.home, "outside-hardlink-target.txt");
        writeFileSync(outsideHardlink, "OUTSIDE_UNMODIFIED\n", "utf8");
        chmodSync(outsideHardlink, 0o644);
        const outsideStatBefore = statSync(outsideHardlink);
        const hardlinkedNote = join(notesDir, "hardlinked-note.md");
        linkSync(outsideHardlink, hardlinkedNote);

        const hardlinkRes = await h.api("POST", `/sessions/${id}/promote`, {
          target: "note",
          filename: "hardlinked-note.md",
          title: "Atomic Replace Hardlink Check",
        });
        expect(hardlinkRes.status).toBe(409);
        expect((hardlinkRes.body as { error: { code: string } }).error.code).toBe(
          "file_already_exists",
        );
        expect(readFileSync(outsideHardlink, "utf8")).toBe("OUTSIDE_UNMODIFIED\n");
        expect(statSync(outsideHardlink).mode & 0o777).toBe(0o644);
        expect(statSync(hardlinkedNote).ino).toBe(outsideStatBefore.ino);
        expect(readdirSync(notesDir).filter((name) => name.startsWith(".promote-"))).toEqual([]);

        const wsDir = everydayWorkspaceDir(h.server.services.paths.home);
        const outsideWs = join(h.home, "outside-ws-target");
        mkdirSync(outsideWs, { recursive: true });
        chmodSync(outsideWs, 0o755);
        rmSync(wsDir, { recursive: true, force: true });
        symlinkSync(outsideWs, wsDir);
        try {
          const wsSymlinkRes = await h.api("POST", `/sessions/${id}/promote`, {
            target: "note",
            filename: "escaped-via-ws.md",
          });
          expect(wsSymlinkRes.status).toBe(400);
          expect(existsSync(join(outsideWs, "notes", "escaped-via-ws.md"))).toBe(false);
          expect(statSync(outsideWs).mode & 0o777).toBe(0o755);
        } finally {
          rmSync(wsDir, { force: true });
        }
      }
    } finally {
      blockGit = false;
    }
  });

  it("promotes everyday session to project via single-core af boundary and rejects promote on code sessions", async () => {
    afWriteCalls.length = 0;

    const everydayStart = StartSessionResponse.parse(
      (
        await h.api("POST", "/sessions", {
          projectId: null,
          role: "agent",
          sessionMode: "doc",
          lens: "writing_planning",
          provider: "fake",
          input: { text: "Draft launch checklist for Q3 rollout" },
        })
      ).body,
    );
    if (everydayStart.status !== "started") throw new Error(everydayStart.status);
    await settled(everydayStart.sessionId);

    const draftRes = await h.api("POST", `/sessions/${everydayStart.sessionId}/promote`, {
      target: "project",
      projectId: h.projectId,
      title: "Q3 Rollout",
    });
    expect(draftRes.status).toBe(200);
    const draft = PromoteSessionResponse.parse(draftRes.body);
    expect(draft.target).toBe("project");
    if (draft.target === "project") {
      expect(draft.action).toBe("draft_card");
      expect(draft.projectId).toBe(h.projectId);
      expect(draft.afStartDraft.projectId).toBe(h.projectId);
      expect(draft.afStartDraft.title).toBe("Q3 Rollout");
      expect(draft.afStartDraft.brief).toContain("## Problem");
    }

    const regRes = await h.api("POST", `/sessions/${everydayStart.sessionId}/promote`, {
      target: "project",
      path: "/tmp/new-local-repo",
      title: "New Repo Launch",
    });
    expect(regRes.status).toBe(200);
    const registered = PromoteSessionResponse.parse(regRes.body);
    expect(registered.target).toBe("project");
    if (registered.target === "project") {
      expect(registered.action).toBe("registered_project");
      expect(registered.projectId).toBe("proj-everyday-123");
      expect(registered.projectPath).toBe("/tmp/new-local-repo");
    }
    const prdsDir = join(everydayWorkspaceDir(h.server.services.paths.home), "prds");
    const badProjectPath = await h.api("POST", `/sessions/${everydayStart.sessionId}/promote`, {
      target: "project",
      path: "--flag-injection",
      filename: "should-not-write-flag.md",
    });
    expect(badProjectPath.status).toBe(400);
    expect((badProjectPath.body as { error: { code: string } }).error.code).toBe(
      "invalid_project_path",
    );
    expect(existsSync(join(prdsDir, "should-not-write-flag.md"))).toBe(false);

    const missingProject = await h.api("POST", `/sessions/${everydayStart.sessionId}/promote`, {
      target: "project",
      projectId: "nonexistent-project-id",
      filename: "should-not-write-missing.md",
    });
    expect(missingProject.status).toBe(404);
    expect(existsSync(join(prdsDir, "should-not-write-missing.md"))).toBe(false);

    expect(afWriteCalls).toEqual([
      expect.objectContaining({
        argv: ["project", "add", "/tmp/new-local-repo"],
        kind: "write",
        human: true,
      }),
    ]);

    const codeId = await h.startFakeSession("Regular code session");
    const promoteCode = await h.api("POST", `/sessions/${codeId}/promote`, {
      target: "note",
    });
    expect(promoteCode.status).toBe(400);
    expect((promoteCode.body as { error: { code: string } }).error.code).toBe(
      "invalid_session_mode",
    );
  });

  it("produces clean anti-sycophancy prompts for all five lenses without git or coding boilerplate", () => {
    const prompts = ALL_LENSES.map((lens) =>
      buildEverydaySystemPrompt({ sessionMode: "ideation", lens }),
    );
    expect(new Set(prompts).size).toBe(5);
    for (const prompt of prompts) {
      expect(prompt).toContain("Everyday Thinking Studio");
      expect(prompt).not.toContain("git worktree");
      expect(prompt).not.toContain("create_pull_request");
    }
  });

  it("keeps distinct Korean-titled promotes separate and returns 409 on duplicate explicit filenames", async () => {
    const startA = StartSessionResponse.parse(
      (
        await h.api("POST", "/sessions", {
          projectId: null,
          role: "agent",
          sessionMode: "ideation",
          provider: "fake",
          title: "가격 전략 검토",
          input: { text: "첫 번째 가격 정책 아이디어" },
        })
      ).body,
    );
    const startB = StartSessionResponse.parse(
      (
        await h.api("POST", "/sessions", {
          projectId: null,
          role: "agent",
          sessionMode: "ideation",
          provider: "fake",
          title: "가격 전략 검토",
          input: { text: "두 번째 가격 정책 아이디어" },
        })
      ).body,
    );
    if (startA.status !== "started" || startB.status !== "started") {
      throw new Error("expected everyday sessions to start");
    }
    await settled(startA.sessionId);
    await settled(startB.sessionId);

    const prdARes = await h.api("POST", `/sessions/${startA.sessionId}/promote`, {
      target: "prd",
      title: "가격 전략 검토",
    });
    const prdBRes = await h.api("POST", `/sessions/${startB.sessionId}/promote`, {
      target: "prd",
      title: "가격 전략 검토",
    });
    expect(prdARes.status).toBe(200);
    expect(prdBRes.status).toBe(200);
    const prdA = PromoteSessionResponse.parse(prdARes.body);
    const prdB = PromoteSessionResponse.parse(prdBRes.body);
    if (prdA.target !== "prd" || prdB.target !== "prd") throw new Error("expected prds");
    expect(prdA.fileName).not.toBe(prdB.fileName);
    expect(readFileSync(prdA.path, "utf8")).toContain("첫 번째 가격 정책 아이디어");
    expect(readFileSync(prdB.path, "utf8")).toContain("두 번째 가격 정책 아이디어");

    const noteARes = await h.api("POST", `/sessions/${startA.sessionId}/promote`, {
      target: "note",
      title: "출시 체크리스트",
    });
    const noteBRes = await h.api("POST", `/sessions/${startB.sessionId}/promote`, {
      target: "note",
      title: "출시 체크리스트",
    });
    expect(noteARes.status).toBe(200);
    expect(noteBRes.status).toBe(200);
    const noteA = PromoteSessionResponse.parse(noteARes.body);
    const noteB = PromoteSessionResponse.parse(noteBRes.body);
    if (noteA.target !== "note" || noteB.target !== "note") throw new Error("expected notes");
    expect(noteA.fileName).not.toBe(noteB.fileName);
    expect(readFileSync(noteA.path, "utf8")).toContain("첫 번째 가격 정책 아이디어");
    expect(readFileSync(noteB.path, "utf8")).toContain("두 번째 가격 정책 아이디어");

    const explicitFirst = await h.api("POST", `/sessions/${startA.sessionId}/promote`, {
      target: "prd",
      filename: "unique-korean-prd.md",
      title: "첫 번째 문서",
    });
    expect(explicitFirst.status).toBe(200);
    const firstParsed = PromoteSessionResponse.parse(explicitFirst.body);
    if (firstParsed.target !== "prd") throw new Error("expected prd");
    const originalBody = readFileSync(firstParsed.path, "utf8");

    const explicitDup = await h.api("POST", `/sessions/${startB.sessionId}/promote`, {
      target: "prd",
      filename: "unique-korean-prd.md",
      title: "덮어쓰기 시도",
    });
    expect(explicitDup.status).toBe(409);
    expect((explicitDup.body as { error: { code: string } }).error.code).toBe(
      "file_already_exists",
    );
    expect(readFileSync(firstParsed.path, "utf8")).toBe(originalBody);

    const secondPrdSameSession = await h.api("POST", `/sessions/${startA.sessionId}/promote`, {
      target: "prd",
      title: "가격 전략 검토",
    });
    expect(secondPrdSameSession.status).toBe(200);
    const secondPrd = PromoteSessionResponse.parse(secondPrdSameSession.body);
    if (secondPrd.target !== "prd") throw new Error("expected prd");
    expect(secondPrd.fileName).not.toBe(prdA.fileName);
    expect(secondPrd.fileName).toMatch(/-2\.md$/);
    expect(readFileSync(prdA.path, "utf8")).toContain("첫 번째 가격 정책 아이디어");
    expect(readFileSync(secondPrd.path, "utf8")).toContain("첫 번째 가격 정책 아이디어");

    const projectDraftSameSession = await h.api("POST", `/sessions/${startA.sessionId}/promote`, {
      target: "project",
      projectId: h.projectId,
      title: "가격 전략 검토",
    });
    expect(projectDraftSameSession.status).toBe(200);
    const projectDraft = PromoteSessionResponse.parse(projectDraftSameSession.body);
    if (projectDraft.target !== "project") throw new Error("expected project");
    expect(projectDraft.prdPath).not.toBe(prdA.path);
    expect(projectDraft.prdPath).not.toBe(secondPrd.path);

    const secondNoteSameSession = await h.api("POST", `/sessions/${startA.sessionId}/promote`, {
      target: "note",
      title: "출시 체크리스트",
    });
    expect(secondNoteSameSession.status).toBe(200);
    const secondNote = PromoteSessionResponse.parse(secondNoteSameSession.body);
    if (secondNote.target !== "note") throw new Error("expected note");
    expect(secondNote.fileName).not.toBe(noteA.fileName);

    afWriteCalls.length = 0;
    const collidingProjectRegister = await h.api("POST", `/sessions/${startB.sessionId}/promote`, {
      target: "project",
      path: "/tmp/should-not-register-on-collision",
      filename: "unique-korean-prd.md",
      title: "충돌 등록 시도",
    });
    expect(collidingProjectRegister.status).toBe(409);
    expect((collidingProjectRegister.body as { error: { code: string } }).error.code).toBe(
      "file_already_exists",
    );
    expect(afWriteCalls).toEqual([]);
  });
});

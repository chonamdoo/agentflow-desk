import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { RunnerCommandName, RunnerCommandOf, UserInput } from "@codeden/contracts";
import { omittedNonUtf8Placeholder } from "@codeden/providers";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { McpTokenStore } from "../src/mcp/tokens";
import type { ArtifactService } from "../src/services/artifacts";
import { ServiceError } from "../src/services/errors";
import type { ProjectService } from "../src/services/projects/project-service";
import type { RunnerPort } from "../src/services/runner-port";
import { SessionLauncher } from "../src/services/sessions/launcher";
import { sampleSession } from "./helpers";
import { createAttachmentFixture, owner } from "./support/attachments";
import { createGithubEnv, type GithubEnv } from "./support/github-env";

describe("t3code Phase-1 server guards (#40310 non-UTF-8 attachment isolation, #40284/#40300 role MCP readiness gate)", () => {
  let attachFixture: ReturnType<typeof createAttachmentFixture>;
  let artifacts: ArtifactService;
  let env: GithubEnv;

  beforeEach(() => {
    attachFixture = createAttachmentFixture();
    ({ artifacts } = attachFixture);
    env = createGithubEnv();
  });

  afterEach(async () => {
    await attachFixture.close();
    await env.close();
  });

  it("#40310: normalizes UTF-16 BOM uploads to UTF-8 and isolates GBK/EUC-KR non-UTF-8 uploads without poisoning subsequent turns", () => {
    const utf16Bytes = Buffer.concat([
      Buffer.from([0xff, 0xfe]),
      Buffer.from("name,value\nalpha,1\n", "utf16le"),
    ]);
    const utf16Input: UserInput = {
      text: "Check utf16 csv",
      attachments: [
        {
          type: "file",
          path: "utf16.csv",
          name: "utf16.csv",
          mediaType: "text/csv",
          source: { type: "base64", data: utf16Bytes.toString("base64") },
        },
      ],
    };
    const storedUtf16 = artifacts.externalizeAttachments(utf16Input, owner);
    const resolvedUtf16 = artifacts.resolveAttachments(storedUtf16, owner);
    expect(resolvedUtf16.attachments).toHaveLength(1);
    const utf16Attachment = resolvedUtf16.attachments[0];
    if (utf16Attachment?.type !== "file") throw new Error("expected file attachment");
    expect(readFileSync(utf16Attachment.path, "utf8")).toBe("name,value\nalpha,1\n");

    const gbkBytes = Buffer.from([0xb0, 0xa1, 0x2c, 0xc4, 0xe3, 0xba, 0xc3, 0x0a]);
    const gbkInput: UserInput = {
      text: "Inspect export",
      attachments: [
        {
          type: "file",
          path: "export.csv",
          name: "export.csv",
          mediaType: "text/csv",
          source: { type: "base64", data: gbkBytes.toString("base64") },
        },
      ],
    };
    const storedGbk = artifacts.externalizeAttachments(gbkInput, owner);
    expect(storedGbk.attachments).toHaveLength(1);

    const resolvedGbk = artifacts.resolveAttachments(storedGbk, owner);
    expect(resolvedGbk.attachments).toEqual([]);
    expect(resolvedGbk.text).toContain("Inspect export");
    expect(resolvedGbk.text).toContain(omittedNonUtf8Placeholder("export.csv"));

    const plainFollowUp: UserInput = { text: "Next plain turn", attachments: [] };
    expect(artifacts.resolveAttachments(plainFollowUp, owner)).toEqual(plainFollowUp);

    const localBadPath = join(attachFixture.dir, "local-gbk.csv");
    writeFileSync(localBadPath, gbkBytes);
    const resolvedLocal = artifacts.resolveAttachments(
      {
        text: "Local bad file",
        attachments: [
          { type: "file", path: localBadPath, name: "local-gbk.csv", mediaType: "text/csv" },
        ],
      },
      owner,
    );
    expect(resolvedLocal.attachments).toEqual([]);
    expect(resolvedLocal.text).toContain(omittedNonUtf8Placeholder("local-gbk.csv"));
  });

  it("#40284/#40300: PM and Orchestrator role sessions wait for MCP proxy readiness before session.start and fail closed when MCP stays unavailable", async () => {
    const startedCommands: Array<RunnerCommandOf<"session.start">> = [];
    let currentProxyUrl: string | null = null;
    let resolveProxy: ((url: string | null) => void) | undefined;

    const delayedRunner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "r-mcp-gate",
      providers: () =>
        [
          {
            id: "claude",
            displayName: "Claude",
            capabilities: { resume: true, vendorHistory: false },
          },
        ] as unknown as ReturnType<RunnerPort["providers"]>,
      mcpProxyUrl: () => currentProxyUrl,
      waitForConnection: async () => true,
      waitForMcpProxy: async () =>
        new Promise<string | null>((resolve) => {
          resolveProxy = (url) => {
            currentProxyUrl = url;
            resolve(url);
          };
        }),
      request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
        if (command.name === "workspace.prepare") {
          return {
            cwd: env.dir,
            worktreePath: null,
            branch: null,
            baseBranch: null,
            setupNote: null,
          };
        }
        if (command.name === "session.start") {
          startedCommands.push(command);
          return { resumeToken: "res-pm-1" };
        }
        return {};
      }) as RunnerPort["request"],
    };

    const tokens = new McpTokenStore(env.db.db);
    const launcher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: () => env.localProject,
      } as unknown as ProjectService,
      runner: delayedRunner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
      mcpReadyTimeoutMs: 500,
    });

    const pmSession = {
      ...sampleSession,
      id: "sess-pm-gate",
      role: "pm" as const,
      projectId: env.localProject.id,
      status: "starting" as const,
      cwd: env.dir,
    };
    env.repo.create(pmSession, {
      workspaceMode: "repo_root",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });

    const launchPromise = launcher.launch(pmSession.id, {
      workspace: { mode: "repo_root" },
      input: { text: "Check project status", attachments: [] },
    });

    await new Promise((r) => setTimeout(r, 40));
    expect(startedCommands).toHaveLength(0);

    resolveProxy?.("http://127.0.0.1:41234/mcp");
    await launchPromise;

    expect(startedCommands).toHaveLength(1);
    expect(startedCommands[0]?.options.mcpServers).toHaveLength(1);
    expect(startedCommands[0]?.options.mcpServers[0]).toMatchObject({
      transport: "http",
      url: "http://127.0.0.1:41234/mcp",
      trusted: true,
    });

    const deadMcpRunner: RunnerPort = {
      ...delayedRunner,
      mcpProxyUrl: () => null,
      waitForMcpProxy: async () => null,
    };
    const deadLauncher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: () => env.localProject,
      } as unknown as ProjectService,
      runner: deadMcpRunner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
      mcpReadyTimeoutMs: 50,
    });

    const orchSession = {
      ...sampleSession,
      id: "sess-orch-gate-fail",
      role: "orchestrator" as const,
      projectId: null,
      status: "starting" as const,
      cwd: env.dir,
    };
    env.repo.create(orchSession, {
      workspaceMode: "repo_root",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });

    await expect(
      deadLauncher.resume(orchSession, { text: "List projects", attachments: [] }),
    ).rejects.toSatisfy(
      (err: unknown) => err instanceof ServiceError && err.code === "mcp_not_ready",
    );
    expect(startedCommands).toHaveLength(1);
  });
});

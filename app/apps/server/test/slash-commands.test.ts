import { mkdirSync, mkdtempSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import {
  type ProviderCommand,
  type Session,
  SessionFileList,
  SlashCommandList,
} from "@codeden/contracts";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import type { Db } from "../src/db/client";
import { AgentConfigService } from "../src/services/agent-config/agent-config-service";
import { filesUnder } from "../src/services/agent-config/discovery";
import type { NoticeCards } from "../src/services/orchestration/cards";
import { NoticeDelivery } from "../src/services/orchestration/delivery";
import type { NoticeStore } from "../src/services/orchestration/notices";
import type { ProjectService } from "../src/services/projects/project-service";
import type { SessionRepo } from "../src/services/sessions/repo";
import { type Harness, startHarness, TOKEN } from "./support/harness";
import { removeTree } from "./support/remove-tree";

function put(path: string, content: string): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, content);
}

describe("GET /api/sessions/:id/commands", () => {
  let h: Harness;

  beforeAll(async () => {
    h = await startHarness();
  });
  afterAll(async () => {
    await h?.close();
  });

  const get = (path: string) =>
    fetch(`${h.server.url}/api${path}`, { headers: { authorization: `Bearer ${TOKEN}` } });

  it("serves a session's commands, including the ones its provider reports", async () => {
    const sessionId = await h.startFakeSession();
    // The composer's `/` menu reads this route (it showed nothing while the route was missing).
    const res = await get(`/sessions/${sessionId}/commands`);
    const text = await res.text();
    expect({ status: res.status, text }).toMatchObject({ status: 200 });
    // The Fake provider reports one built-in command when its session opens.
    expect(SlashCommandList.parse(JSON.parse(text))).toEqual([
      {
        name: "echo",
        description: "Reply with the message (Fake provider)",
        kind: "command",
        provider: "fake",
      },
    ]);
  });

  it("answers 404 for an unknown session", async () => {
    const res = await get("/sessions/no-such-session/commands");
    expect(res.status).toBe(404);
    expect(await res.json()).toMatchObject({ error: { code: "session_not_found" } });
  });

  it("serves a project's commands and files for the New session draft, with the token", async () => {
    put(
      join(h.repo, ".claude", "commands", "release.md"),
      "---\ndescription: Cut a release\n---\n",
    );
    const res = await get(`/projects/${h.projectId}/commands?provider=claude`);
    expect(res.status).toBe(200);
    expect(SlashCommandList.parse(await res.json())).toContainEqual({
      name: "release",
      description: "Cut a release",
      kind: "command",
      provider: "claude",
    });
    // The provider is required: it decides which files apply.
    expect((await get(`/projects/${h.projectId}/commands`)).status).toBe(400);

    const files = await get(`/projects/${h.projectId}/files`);
    expect(files.status).toBe(200);
    const list = SessionFileList.parse(await files.json());
    expect(list.entries).toContainEqual({
      path: ".claude/commands/release.md",
      kind: "file",
      sizeBytes: expect.any(Number),
    });

    const anonymous = await fetch(`${h.server.url}/api/projects/${h.projectId}/files`);
    expect(anonymous.status).toBe(401);
  });
});

describe("a session's `/` commands and skills", () => {
  let dir: string;
  let home: string;
  let repo: string;
  let session: { provider: string; cwd: string; projectId: string | null };
  let reported: ProviderCommand[] | null;
  let service: AgentConfigService;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "codeden-slash-"));
    home = join(dir, "home");
    repo = join(dir, "repo");
    mkdirSync(join(repo, ".git"), { recursive: true });
    mkdirSync(home, { recursive: true });
    session = { provider: "claude", cwd: repo, projectId: "p1" };
    reported = null;
    service = new AgentConfigService({
      home,
      projects: { get: (id: string) => ({ id, path: repo }) } as unknown as ProjectService,
      repo: { get: () => session } as unknown as SessionRepo,
      backupDir: join(dir, "backups"),
      disabledHooksFile: join(dir, "disabled-hooks.json"),
      mcpProxyUrl: () => null,
      runner: { request: () => Promise.reject(new Error("no runner")) },
      reportedCommands: () => reported,
    });
  });
  afterEach(() => removeTree(dir));

  const list = () => SlashCommandList.parse(service.slashCommands("s1"));

  it("lists user and project skills and custom commands, then what the provider reports", () => {
    put(
      join(home, ".claude", "skills", "deploy", "SKILL.md"),
      "---\nname: deploy\ndescription: Ship the app\n---\nSteps\n",
    );
    put(join(repo, ".claude", "skills", "lint", "SKILL.md"), "---\nname: lint\n---\n");
    put(
      join(repo, ".claude", "commands", "frontend", "fix-issue.md"),
      "---\ndescription: Fix a GitHub issue\nargument-hint: [issue-number]\n---\nFix #$1.\n",
    );
    put(join(repo, ".claude", "commands", "notes.md"), "---\ndescription: Project notes\n---\n");
    // A user command of the same name is shadowed by the project's.
    put(join(home, ".claude", "commands", "notes.md"), "# Summarize my notes\n\nMore text\n");
    put(join(home, ".claude", "commands", "standup.md"), "# Write my standup\n\nMore text\n");
    put(join(home, ".claude", "commands", "has space.md"), "Not completable\n");
    const claude = { kind: "command", provider: "claude" } as const;

    // Before the provider has reported anything: what the files say.
    expect(list()).toEqual([
      { name: "deploy", description: "Ship the app", kind: "skill", provider: "claude" },
      {
        name: "frontend:fix-issue",
        description: "Fix a GitHub issue",
        ...claude,
        argumentHint: "[issue-number]",
      },
      { name: "lint", description: "", kind: "skill", provider: "claude" },
      { name: "notes", description: "Project notes", ...claude },
      { name: "standup", description: "Write my standup", ...claude },
    ]);

    // Once it has, reported commands union with discovered skills/commands (reported wins on builtins/metadata).
    reported = [
      { name: "compact", description: "Free up context", builtin: true },
      { name: "deploy", description: "deploy (user)" },
      { name: "frontend:fix-issue", description: "Fix a GitHub issue (project)" },
      { name: "plugin:review", description: "Review a PR", argumentHint: "<pr>" },
    ];
    expect(list()).toEqual([
      { name: "compact", description: "Free up context", ...claude },
      { name: "deploy", description: "Ship the app", kind: "skill", provider: "claude" },
      {
        name: "frontend:fix-issue",
        description: "Fix a GitHub issue",
        ...claude,
        argumentHint: "[issue-number]",
      },
      { name: "lint", description: "", kind: "skill", provider: "claude" },
      { name: "notes", description: "Project notes", ...claude },
      { name: "plugin:review", description: "Review a PR", ...claude, argumentHint: "<pr>" },
      { name: "standup", description: "Write my standup", ...claude },
    ]);
  });

  it("keeps the discovered skills when the provider reports an empty list", () => {
    put(
      join(home, ".claude", "skills", "deploy", "SKILL.md"),
      "---\nname: deploy\ndescription: Ship the app\n---\n",
    );
    reported = [];
    expect(list()).toEqual([
      { name: "deploy", description: "Ship the app", kind: "skill", provider: "claude" },
    ]);
  });

  it("shows the built-in a name runs, even when a skill or a custom row shares it", () => {
    put(
      join(home, ".claude", "skills", "compact", "SKILL.md"),
      "---\nname: compact\ndescription: My compact skill\n---\n",
    );
    const builtin = {
      name: "compact",
      description: "Free up context",
      argumentHint: "<instructions>",
      builtin: true,
    };
    const custom = { name: "compact", description: "My compact skill" };
    const shown = {
      name: "compact",
      description: "Free up context",
      kind: "command",
      provider: "claude",
      argumentHint: "<instructions>",
    };
    for (const rows of [[builtin, custom], [custom, builtin], [builtin]]) {
      reported = rows;
      expect(list()).toEqual([shown]);
    }
  });

  it("fills a description and argument hint the files lack from the provider's row", () => {
    put(join(repo, ".claude", "skills", "lint", "SKILL.md"), "---\nname: lint\n---\n");
    reported = [{ name: "lint", description: "Run the linter", argumentHint: "<path>" }];
    expect(list()).toEqual([
      {
        name: "lint",
        description: "Run the linter",
        kind: "skill",
        provider: "claude",
        argumentHint: "<path>",
      },
    ]);
  });

  it("gives a session outside any project only user-level entries", () => {
    put(join(home, ".claude", "commands", "standup.md"), "Write my standup\n");
    put(join(repo, ".claude", "commands", "release.md"), "Cut a release\n");
    const outside = join(dir, "orchestrator");
    mkdirSync(outside);
    session = { provider: "claude", cwd: outside, projectId: null };
    expect(list().map((c) => c.name)).toEqual(["standup"]);
  });

  it("is empty for a session in a folder with none, and keeps a provider's skills", () => {
    session = { provider: "codex", cwd: repo, projectId: "p1" };
    expect(list()).toEqual([]);
    // Codex skills apply; Claude's command files don't.
    put(join(repo, ".agents", "skills", "lint", "SKILL.md"), "---\nname: lint\n---\n");
    put(join(repo, ".claude", "commands", "release.md"), "Cut a release\n");
    expect(list()).toEqual([{ name: "lint", description: "", kind: "skill", provider: "codex" }]);
  });

  it("lists what a provider would load in the project folder before a session exists", () => {
    put(join(repo, ".claude", "skills", "lint", "SKILL.md"), "---\nname: lint\n---\n");
    put(join(repo, ".claude", "commands", "release.md"), "Cut a release\n");
    put(join(repo, ".agents", "skills", "deploy", "SKILL.md"), "---\nname: deploy\n---\n");
    // Nothing is reported for a draft, even when sessions of the project have reports.
    reported = [{ name: "compact", description: "Free up context", builtin: true }];
    const draft = (provider: string) =>
      SlashCommandList.parse(service.projectSlashCommands("p1", provider));
    expect(draft("claude")).toEqual([
      { name: "deploy", description: "", kind: "skill", provider: "claude" },
      { name: "lint", description: "", kind: "skill", provider: "claude" },
      { name: "release", description: "Cut a release", kind: "command", provider: "claude" },
    ]);
    expect(draft("codex")).toEqual([
      { name: "deploy", description: "", kind: "skill", provider: "codex" },
    ]);
    expect(draft("fake")).toEqual([]);
  });

  it("discovers symlinked skill directories and command files without symlink recursion loops", () => {
    const externalSkill = join(dir, "external-skills", "linked-skill");
    put(
      join(externalSkill, "SKILL.md"),
      "---\nname: linked-skill\ndescription: From a symlink\n---\nBody\n",
    );
    mkdirSync(join(home, ".claude", "skills"), { recursive: true });
    symlinkSync(externalSkill, join(home, ".claude", "skills", "linked-skill"), "dir");
    symlinkSync(join(dir, "does-not-exist"), join(home, ".claude", "skills", "broken-link"), "dir");

    const externalCommands = join(dir, "external-commands");
    put(join(externalCommands, "linked-cmd.md"), "---\ndescription: Linked command\n---\n");
    mkdirSync(join(home, ".claude", "commands"), { recursive: true });
    symlinkSync(externalCommands, join(home, ".claude", "commands", "ext"), "dir");
    symlinkSync(join(home, ".claude", "commands"), join(externalCommands, "loop"), "dir");

    expect(filesUnder(join(home, ".claude", "commands"))).toContain(
      join(home, ".claude", "commands", "ext", "linked-cmd.md"),
    );
    expect(list()).toEqual([
      {
        name: "ext:linked-cmd",
        description: "Linked command",
        kind: "command",
        provider: "claude",
      },
      {
        name: "linked-skill",
        description: "From a symlink",
        kind: "skill",
        provider: "claude",
      },
    ]);
  });

  it("scans ~/.agents/skills and project .agents/skills for Claude with .claude/skills precedence", () => {
    put(
      join(home, ".claude", "skills", "shared", "SKILL.md"),
      "---\nname: shared\ndescription: From claude dir\n---\n",
    );
    put(
      join(home, ".agents", "skills", "shared", "SKILL.md"),
      "---\nname: shared\ndescription: From agents dir\n---\n",
    );
    put(
      join(home, ".agents", "skills", "user-agent-skill", "SKILL.md"),
      "---\nname: user-agent-skill\ndescription: Shared user skill\n---\n",
    );
    put(
      join(repo, ".agents", "skills", "repo-agent-skill", "SKILL.md"),
      "---\nname: repo-agent-skill\ndescription: Shared repo skill\n---\n",
    );

    expect(list()).toEqual([
      {
        name: "repo-agent-skill",
        description: "Shared repo skill",
        kind: "skill",
        provider: "claude",
      },
      {
        name: "shared",
        description: "From claude dir",
        kind: "skill",
        provider: "claude",
      },
      {
        name: "user-agent-skill",
        description: "Shared user skill",
        kind: "skill",
        provider: "claude",
      },
    ]);
  });

  it("discovers agy skills (including builtin and symlinks) and generic .agents/skills for other providers", () => {
    const linked = join(dir, "ext-agy-skill");
    put(join(linked, "SKILL.md"), "---\nname: agy-user\ndescription: User agy skill\n---\n");
    const agySkills = join(home, ".gemini", "antigravity-cli", "skills");
    mkdirSync(agySkills, { recursive: true });
    symlinkSync(linked, join(agySkills, "agy-user"), "dir");
    put(
      join(home, ".gemini", "antigravity-cli", "builtin", "skills", "agy-builtin", "SKILL.md"),
      "---\nname: agy-builtin\ndescription: Builtin agy skill\n---\n",
    );
    put(
      join(home, ".agents", "skills", "shared-skill", "SKILL.md"),
      "---\nname: shared-skill\ndescription: Shared skill\n---\n",
    );
    put(
      join(repo, ".agents", "skills", "repo-skill", "SKILL.md"),
      "---\nname: repo-skill\ndescription: Repo skill\n---\n",
    );

    session = { provider: "agy", cwd: repo, projectId: "p1" };
    expect(list()).toEqual([
      { name: "agy-builtin", description: "Builtin agy skill", kind: "skill", provider: "agy" },
      { name: "agy-user", description: "User agy skill", kind: "skill", provider: "agy" },
      { name: "repo-skill", description: "Repo skill", kind: "skill", provider: "agy" },
      { name: "shared-skill", description: "Shared skill", kind: "skill", provider: "agy" },
    ]);

    session = { provider: "cursor", cwd: repo, projectId: "p1" };
    expect(list()).toEqual([
      { name: "repo-skill", description: "Repo skill", kind: "skill", provider: "cursor" },
      { name: "shared-skill", description: "Shared skill", kind: "skill", provider: "cursor" },
    ]);
  });

  it("keeps leading user slash commands ahead of injected role status digests", () => {
    const digest = '<codeden_status scope="all projects">\nRunning: none\n</codeden_status>';
    const delivery = new NoticeDelivery({
      db: {} as Db,
      notices: {
        undelivered: () => [],
        markDelivered: () => {},
        markReturned: () => {},
      } as unknown as NoticeStore,
      cards: { add: () => {}, remove: () => {} } as unknown as NoticeCards,
      wakes: { request: () => {} },
      digestFor: () => digest,
      projectName: () => "demo",
      session: () => undefined,
      projectIds: () => [],
    });
    const orch = { id: "s-orch", role: "orchestrator", projectId: null } as unknown as Session;
    const slashOut = delivery.decorate(orch, { text: "/review src/app.ts", attachments: [] });
    expect(slashOut.input.text).toBe(`/review src/app.ts\n\n${digest}`);
    const normalOut = delivery.decorate(orch, { text: "Check status", attachments: [] });
    expect(normalOut.input.text).toBe(`${digest}\n\nCheck status`);
  });
});

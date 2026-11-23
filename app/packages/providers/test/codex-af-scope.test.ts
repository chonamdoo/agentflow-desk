import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentEvent, SessionOptions } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CodexSession } from "../src/codex/session";

const fakeCodex = {
  kind: "node-script" as const,
  path: process.execPath,
  script: join(import.meta.dirname, "fixtures", "fake-codex", "app-server.mjs"),
};
const fakeAf = join(import.meta.dirname, "fixtures", "fake-af", "af");
const WAIT = { timeout: 5000 };

describe("Codex worker under af scope exec", () => {
  let dir: string;
  let archive: string;
  let codexLog: string;
  let afLog: string;
  let statusFile: string;
  const keys = [
    "FAKE_CODEX_LOG",
    "FAKE_CODEX_ARCHIVE",
    "FAKE_CODEX_TURN",
    "CODEDEN_HOME",
    "AFDESK_TEST",
  ] as const;
  const saved = new Map<string, string | undefined>();
  const open: CodexSession[] = [];

  beforeEach(() => {
    for (const key of keys) saved.set(key, process.env[key]);
    dir = mkdtempSync(join(tmpdir(), "codex-af-scope-"));
    archive = join(dir, "archived.json");
    codexLog = join(dir, "codex.log");
    afLog = join(dir, "af.log");
    statusFile = join(dir, "status.json");
    writeFileSync(archive, "[]");
    process.env.FAKE_CODEX_LOG = codexLog;
    process.env.FAKE_CODEX_ARCHIVE = archive;
    process.env.CODEDEN_HOME = dir;
    process.env.AFDESK_TEST = "1";
  });

  afterEach(async () => {
    await Promise.all(open.splice(0).map((s) => s.close()));
    for (const key of keys) {
      const value = saved.get(key);
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
    rmSync(dir, { recursive: true, force: true });
  });

  const options = (scoped: boolean, env: Record<string, string> = {}): SessionOptions => ({
    sessionId: "s1",
    env: { FAKE_AF_LOG: afLog, ...env },
    role: "agent",
    cwd: dir,
    autonomy: "auto",
    mcpServers: [],
    additionalDirectories: [],
    planMode: false,
    ...(scoped
      ? { afScope: { run: "run-1", task: "t1", attempt: 1, statusFile, afPath: fakeAf } }
      : {}),
  });

  const archived = (): string[] => JSON.parse(readFileSync(archive, "utf8"));
  const initializes = (): number =>
    existsSync(codexLog)
      ? readFileSync(codexLog, "utf8")
          .trim()
          .split("\n")
          .filter((line) => (JSON.parse(line) as { method: string }).method === "initialize").length
      : 0;
  const spawnLog = () =>
    readFileSync(join(dir, "spawn-log.jsonl"), "utf8")
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line) as { pid: number; argv0: string; session: string | null });

  async function openSession(scoped: boolean, env?: Record<string, string>) {
    const session = new CodexSession(options(scoped, env), {
      executable: fakeCodex,
      archiveTimeoutMs: 100,
    });
    await session.start();
    open.push(session);
    const events: AgentEvent[] = [];
    void (async () => {
      for await (const e of session.events as AsyncIterable<AgentEvent>) events.push(e);
    })();
    return { session, events };
  }

  it("worker is in leaf: app-server starts through af scope exec and is logged under its session", async () => {
    await openSession(true);

    const call = readFileSync(afLog, "utf8").trim();
    expect(call).toContain("scope exec --run run-1 --role worker --task t1 --attempt 1");
    expect(call).toContain(`--status-file ${statusFile} -- ${process.execPath}`);
    expect(call).toContain("app-server");
    const worker = spawnLog().find((entry) => entry.session === "s1");
    expect(worker?.pid).toBeGreaterThan(1);
    expect(JSON.parse(readFileSync(statusFile, "utf8"))).toEqual({
      scope: "admitted",
      pid: worker?.pid,
    });
    expect(spawnLog()).toContainEqual(expect.objectContaining({ argv0: fakeAf, session: "s1" }));
  });

  it("a refusing af makes the start fail as scope_refused", async () => {
    const session = new CodexSession(options(true, { FAKE_AF_REFUSE: "1" }), {
      executable: fakeCodex,
    });

    await expect(session.start()).rejects.toMatchObject({ code: "scope_refused" });
    expect(JSON.parse(readFileSync(statusFile, "utf8"))).toMatchObject({ scope: "refused" });
  });

  it("no aux process after exit: an af session whose app-server dies archives nothing and spawns nothing more", async () => {
    process.env.FAKE_CODEX_TURN = "exit";
    const { session, events } = await openSession(true);
    expect(session.hasLiveWorker()).toBe(true);
    await session.send({ text: "Go", attachments: [] }, { requireLiveWorker: true });
    await vi.waitFor(() => expect(events.some((e) => e.type === "turn.failed")).toBe(true), WAIT);
    expect(session.hasLiveWorker()).toBe(false);
    await expect(
      session.send({ text: "queued work", attachments: [] }, { requireLiveWorker: true }),
    ).rejects.toMatchObject({ code: "af_no_live_worker" });
    expect(session.events.isClosed).toBe(true);
    expect(session.processExit?.error.code).toBe("provider_exited");
    await new Promise((resolve) => setTimeout(resolve, 400));

    expect(archived()).toEqual([]);
    expect(initializes()).toBe(1);
    expect(readFileSync(afLog, "utf8").trim().split("\n")).toHaveLength(1);
  });

  it("refuses queued turns after the admitted app-server exits while the AF wrapper lives", async () => {
    process.env.FAKE_CODEX_TURN = "exit";
    const { session, events } = await openSession(true, { FAKE_AF_KEEP_WRAPPER: "1" });
    const wrapper = spawnLog().find((entry) => entry.session === "s1");
    const { pid } = JSON.parse(readFileSync(statusFile, "utf8")) as { pid: number };
    if (!wrapper) throw new Error("missing AF wrapper spawn");
    expect(pid).toBeGreaterThan(1);
    expect(pid).not.toBe(wrapper.pid);
    expect(session.hasLiveWorker()).toBe(true);

    await session.send({ text: "Go", attachments: [] }, { requireLiveWorker: true });
    await vi.waitFor(() => expect(() => process.kill(pid, 0)).toThrow(/ESRCH/), WAIT);
    expect(process.kill(wrapper.pid, 0)).toBe(true);
    expect(events.some((event) => event.type === "turn.failed")).toBe(false);
    expect(session.hasLiveWorker()).toBe(false);
    await expect(
      session.send({ text: "queued work", attachments: [] }, { requireLiveWorker: true }),
    ).rejects.toMatchObject({ code: "af_no_live_worker" });
    expect(initializes()).toBe(1);
  });

  it("disable proof: a regular session whose app-server dies still archives its thread through a second app-server", async () => {
    process.env.FAKE_CODEX_TURN = "exit";
    const { session, events } = await openSession(false);
    await session.send({ text: "Go", attachments: [] });
    await vi.waitFor(() => expect(events.some((e) => e.type === "turn.failed")).toBe(true), WAIT);

    await vi.waitFor(() => expect(archived()).toEqual(["thread-1"]), WAIT);
    expect(initializes()).toBe(2);
  });
});

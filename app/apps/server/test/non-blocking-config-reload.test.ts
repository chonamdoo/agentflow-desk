import { mkdirSync, mkdtempSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FactoryLimits, type Project, Settings } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { type Database, openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { AutomationSources } from "../src/services/automations/sources";
import {
  clearProjectConfigCache,
  readProjectConfigAsync,
} from "../src/services/projects/project-config";
import { ProjectService } from "../src/services/projects/project-service";
import { SettingsStore } from "../src/settings-store";
import { removeTree } from "./support/remove-tree";

const AUTOMATION_MD = (name: string) =>
  [
    "---",
    `name: ${name}`,
    "trigger:",
    "  type: manual",
    "action: start_session",
    "provider: fake",
    "autonomy: read_only",
    "---",
    `Run ${name}.`,
  ].join("\n");

let dir: string;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "codeden-nb-cfg-"));
  clearProjectConfigCache();
});

afterEach(async () => {
  clearProjectConfigCache();
  await removeTree(dir);
});

describe("non-blocking config reloads", () => {
  it("reloads automation sources asynchronously, coalesces bursts, and cancels safely on stop()", async () => {
    const db: Database = openDatabase(join(dir, "codeden.db"));
    try {
      const store = new EventStore(db.db);
      const projects = new ProjectService({
        db: db.db,
        store,
        exec: async () => ({
          code: 0,
          stdout: "",
          stderr: "",
          notFound: false,
          timedOut: false,
          path: null,
        }),
        projectsDir: dir,
      });
      const repoDir = join(dir, "repo");
      mkdirSync(join(repoDir, ".codeden", "automations"), { recursive: true });
      const autoFile = join(repoDir, ".codeden", "automations", "nightly.md");
      writeFileSync(autoFile, AUTOMATION_MD("Nightly v1"));

      const now = new Date().toISOString();
      const project = {
        id: "p1",
        kind: "local",
        name: "Widgets",
        slug: "widgets",
        path: repoDir,
        defaultBranch: "main",
        defaultProvider: null,
        autonomy: null,
        autonomyMode: "assisted",
        visionPath: ".codeden/VISION.md",
        factoryLimits: FactoryLimits.parse({}),
        killSwitch: false,
        timezone: "UTC",
        createdAt: now,
        updatedAt: now,
        archivedAt: null,
      } as Project;
      store.append([{ type: "project.created", sessionId: null, payload: { project } }]);

      const committed: string[] = [];
      store.subscribe((batch) => {
        for (const e of batch) {
          if (e.type === "automation.saved") {
            committed.push((e.payload as { automation: { name: string } }).automation.name);
          }
        }
      });

      const sources = new AutomationSources({
        db: db.db,
        store,
        projects,
        globalDir: join(dir, "global-automations"),
        rescanMs: 0,
      });

      const changed1 = await sources.reloadAsync();
      expect(changed1).toBe(true);
      expect(committed).toContain("Nightly v1");

      const first = sources.reloadAsync();
      writeFileSync(autoFile, AUTOMATION_MD("Nightly v2"));
      const second = sources.reloadAsync();
      const results = await Promise.all([first, second]);
      expect(results.some(Boolean)).toBe(true);
      expect(committed).toContain("Nightly v2");

      writeFileSync(autoFile, AUTOMATION_MD("Nightly v3"));
      const inFlight = sources.reloadAsync();
      sources.stop();
      await inFlight;
      expect(committed).not.toContain("Nightly v3");
    } finally {
      db.close();
    }
  });

  it("reads .codeden/project.json asynchronously without returning stale values on same-length same-mtime edits", async () => {
    const repo = join(dir, "proj");
    mkdirSync(join(repo, ".codeden"), { recursive: true });
    const cfgFile = join(repo, ".codeden", "project.json");

    expect(await readProjectConfigAsync(repo)).toBeNull();

    const firstContent = JSON.stringify({ defaultProvider: "codex", checks: ["pnpm test"] });
    const secondContent = JSON.stringify({ defaultProvider: "codex", checks: ["pnpm lint"] });
    expect(secondContent.length).toBe(firstContent.length);

    writeFileSync(cfgFile, firstContent);
    const pinnedMtime = statSync(cfgFile).mtime;
    const [a, b] = await Promise.all([readProjectConfigAsync(repo), readProjectConfigAsync(repo)]);
    expect(a).toEqual({ defaultProvider: "codex", checks: ["pnpm test"], setup: [] });
    expect(b).toEqual(a);

    writeFileSync(cfgFile, secondContent);
    utimesSync(cfgFile, pinnedMtime, pinnedMtime);
    const updated = await readProjectConfigAsync(repo);
    expect(updated).toEqual({ defaultProvider: "codex", checks: ["pnpm lint"], setup: [] });

    writeFileSync(cfgFile, "{ broken json");
    expect(await readProjectConfigAsync(repo)).toBeNull();

    rmSync(cfgFile);
    expect(await readProjectConfigAsync(repo)).toBeNull();
  });

  it("reloads SettingsStore asynchronously without clobbering malformed edits or concurrent updates", async () => {
    const file = join(dir, "settings.json");
    const store = new SettingsStore(file);
    expect(store.get().appearance.theme).toBe("dark");

    const diskUpdated = Settings.parse({ appearance: { theme: "light" } });
    writeFileSync(file, `${JSON.stringify(diskUpdated, null, 2)}\n`);
    const future1 = new Date(Date.now() + 5_000);
    utimesSync(file, future1, future1);

    expect(await store.reloadAsync()).toBe(true);
    expect(store.get().appearance.theme).toBe("light");
    expect(await store.reloadAsync()).toBe(false);

    writeFileSync(file, "{ truncated");
    const future2 = new Date(Date.now() + 10_000);
    utimesSync(file, future2, future2);
    expect(await store.reloadAsync()).toBe(false);
    expect(store.get().appearance.theme).toBe("light");

    const diskDark = Settings.parse({ appearance: { theme: "dark" } });
    writeFileSync(file, `${JSON.stringify(diskDark, null, 2)}\n`);
    const future3 = new Date(Date.now() + 15_000);
    utimesSync(file, future3, future3);

    const reloadPromise = store.reloadAsync();
    store.update({ appearance: { theme: "system" } });
    await reloadPromise;
    expect(store.get().appearance.theme).toBe("system");
  });
});

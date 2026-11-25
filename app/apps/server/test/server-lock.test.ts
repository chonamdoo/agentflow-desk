import { existsSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  AGENTFLOW_SQLITE_FILENAME,
  DESK_SERVER_LOCK_FILENAME,
} from "../src/bots/backup/backup-constants-and-schemas";
import { createEncryptedBackup, restoreEncryptedBackup } from "../src/bots/backup/encrypted-backup";
import { acquireDeskServerLock, type RunningServer, startServer } from "../src/server";
import { removeTree } from "./support/remove-tree";

const TOKEN = "a".repeat(64);
const PASSPHRASE = "server-lock-test-passphrase-1234";

describe("M-05 desk.server.lock lifecycle and restore exclusivity", () => {
  const tempDirs: string[] = [];
  const servers: RunningServer[] = [];

  function makeTempDir(prefix: string): string {
    const dir = mkdtempSync(join(tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
  }

  afterEach(async () => {
    while (servers.length > 0) {
      const srv = servers.pop();
      if (srv) await srv.close().catch(() => undefined);
    }
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir) await removeTree(dir);
    }
  });

  it("acquires desk.server.lock exclusively with current PID, rejects duplicate holders and symlinks, and releases idempotently", async () => {
    const home = makeTempDir("afdesk-lock-unit-");
    const lockHandle = await acquireDeskServerLock(home);
    const lockPath = join(home, DESK_SERVER_LOCK_FILENAME);

    expect(lockHandle.lockPath).toBe(lockPath);
    expect(existsSync(lockPath)).toBe(true);
    expect(readFileSync(lockPath, "utf8").trim()).toBe(String(process.pid));

    await expect(acquireDeskServerLock(home)).rejects.toThrow(/exclusive server lock/i);

    await lockHandle.release();
    expect(existsSync(lockPath)).toBe(false);
    await lockHandle.release();
    expect(existsSync(lockPath)).toBe(false);

    const decoy = join(home, "decoy.txt");
    writeFileSync(decoy, "decoy\n");
    symlinkSync(decoy, lockPath);
    await expect(acquireDeskServerLock(home)).rejects.toThrow();
    rmSync(lockPath, { force: true });

    const reacquired = await acquireDeskServerLock(home);
    expect(existsSync(lockPath)).toBe(true);
    await reacquired.release();
    expect(existsSync(lockPath)).toBe(false);
  });

  it("holds desk.server.lock across startServer lifetime, blocks concurrent servers and backup restore, and releases after close", async () => {
    const home = makeTempDir("afdesk-lock-srv-");
    const outDir = makeTempDir("afdesk-lock-out-");
    const restoreDir = makeTempDir("afdesk-lock-restore-");
    const lockPath = join(home, DESK_SERVER_LOCK_FILENAME);

    const server = await startServer({
      port: 0,
      dataDir: home,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
    });
    servers.push(server);

    expect(existsSync(lockPath)).toBe(true);
    expect(readFileSync(lockPath, "utf8").trim()).toBe(String(process.pid));

    await expect(
      startServer({
        port: 0,
        dataDir: home,
        token: TOKEN,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
      }),
    ).rejects.toThrow(/exclusive server lock/i);

    const bundlePath = join(outDir, "live.afbk");
    const created = await createEncryptedBackup({
      sourceDir: home,
      outputFilePath: bundlePath,
      passphrase: PASSPHRASE,
    });
    expect(created.manifest.files.map((f) => f.relativePath)).toContain(AGENTFLOW_SQLITE_FILENAME);

    rmSync(server.paths.serverLock, { force: true });
    await expect(
      restoreEncryptedBackup({
        bundleFilePath: bundlePath,
        targetDir: restoreDir,
        passphrase: PASSPHRASE,
        liveHomeDir: home,
      }),
    ).rejects.toThrow(/exclusive server lock/i);

    await server.close();
    servers.pop();
    expect(existsSync(lockPath)).toBe(false);

    const restored = await restoreEncryptedBackup({
      bundleFilePath: bundlePath,
      targetDir: restoreDir,
      passphrase: PASSPHRASE,
      liveHomeDir: home,
    });
    expect(restored.restoredFileCount).toBeGreaterThan(0);
    expect(existsSync(lockPath)).toBe(false);

    const restarted = await startServer({
      port: 0,
      dataDir: home,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
    });
    servers.push(restarted);
    expect(existsSync(lockPath)).toBe(true);
  });

  it("releases desk.server.lock cleanly when startServer fails during startup", async () => {
    const home = makeTempDir("afdesk-lock-fail-");
    const lockPath = join(home, DESK_SERVER_LOCK_FILENAME);

    await expect(
      startServer({
        port: -1,
        dataDir: home,
        token: TOKEN,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
      }),
    ).rejects.toThrow();

    expect(existsSync(lockPath)).toBe(false);
  });
});

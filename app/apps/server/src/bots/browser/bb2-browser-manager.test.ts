import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, describe, expect, it } from "vitest";
import { initBotCoreSchema } from "../core/bot-schema";
import { BotBrowserEgressProxy } from "./egress-proxy";
import {
  buildBotChromiumArgs,
  discoverBotBrowserTargets,
  isSandboxUnavailableError,
  launchBotChromium,
} from "./launcher";
import { BotBrowserManager } from "./manager";
import {
  capturePosixProcessIdentity,
  isProcessAlive,
  killVerifiedBotBrowserTree,
} from "./process-tree";
import { BotBrowserSession } from "./session";

const tempDirs: string[] = [];

function makeTempHome(): string {
  const dir = mkdtempSync(join(tmpdir(), "af-bb2-test-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(async () => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir && existsSync(dir)) {
      rmSync(dir, { recursive: true, force: true });
    }
  }
});

describe("BB-2 launcher discovery, sandbox fail-closed, and process tree cleanup", () => {
  it("discovers system Chrome/Edge on macOS and Chromium/Chrome on Ubuntu Linux", () => {
    const macFound = discoverBotBrowserTargets({
      platform: "darwin",
      allowDownloadedChromium: false,
      exists: (p) => p === "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    });
    expect(macFound.map((t) => t.executablePath)).toContain(
      "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    );

    const linuxFound = discoverBotBrowserTargets({
      platform: "linux",
      allowDownloadedChromium: false,
      exists: (p) => p === "/usr/bin/chromium",
    });
    expect(linuxFound.map((t) => t.executablePath)).toEqual(["/usr/bin/chromium"]);
  });

  it("never passes --remote-debugging-port or --no-sandbox in launch flags, enforces WebRTC IP-leak guard", () => {
    const proxy = new BotBrowserEgressProxy();
    (proxy as unknown as { listeningPort: number }).listeningPort = 41234;
    const args = buildBotChromiumArgs(proxy);
    expect(args).toContain("--force-webrtc-ip-handling-policy=disable_non_proxied_udp");
    expect(args).toContain("--enforce-webrtc-ip-permission-check");
    expect(args.some((a) => a.startsWith("--remote-debugging-port"))).toBe(false);
    expect(args).not.toContain("--no-sandbox");
  });

  it("maps OS user-namespace sandbox failures to browser_sandbox_unavailable cleanly", async () => {
    const error = new Error("Failed to move to new namespace: No usable sandbox");
    expect(isSandboxUnavailableError(error)).toBe(true);

    const proxy = new BotBrowserEgressProxy();
    await proxy.start();
    try {
      await expect(
        launchBotChromium({
          platform: "linux",
          allowDownloadedChromium: false,
          proxy,
          exists: () => false,
        }),
      ).rejects.toMatchObject({ code: "browser_unavailable" });
    } finally {
      await proxy.stop();
    }
  });

  it("killAll reaps spawned browser subprocesses cleanly via verified POSIX process identity", async () => {
    const home = makeTempHome();
    const child = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000);"], {
      stdio: "ignore",
    });
    expect(child.pid).toBeTypeOf("number");
    const pid = child.pid ?? 0;
    expect(pid).toBeGreaterThan(0);
    const identity = capturePosixProcessIdentity(pid);
    expect(identity).not.toBeNull();
    expect(isProcessAlive(pid)).toBe(true);

    const manager = new BotBrowserManager({
      homeDir: home,
      launchBrowser: async () =>
        ({
          browser: {
            isConnected: () => true,
            on: () => undefined,
            newContext: async () =>
              ({
                setDefaultTimeout: () => undefined,
                setDefaultNavigationTimeout: () => undefined,
                clearPermissions: async () => undefined,
                route: async () => undefined,
                pages: () => [],
                close: async () => undefined,
              }) as never,
            close: async () => undefined,
          } as never,
          persistentContext: null,
          channel: "synthetic",
          pid,
          posixIdentity: identity,
          headless: true,
        }) satisfies Awaited<ReturnType<typeof launchBotChromium>>,
    });

    await manager.getOrCreateSession("bot_reap");
    expect(manager.trackedPidCount()).toBe(1);

    await manager.killAll("test_estop");
    expect(manager.trackedPidCount()).toBe(0);
    expect(isProcessAlive(pid)).toBe(false);

    if (identity) {
      await killVerifiedBotBrowserTree(identity);
    }
  });
});

describe("BB-2 profile isolation & CAPTCHA/wall input lock", () => {
  it("isolates bot profile strictly under <home>/bot-profiles/<botId>/chromium (0700) away from host secrets", () => {
    const home = makeTempHome();
    mkdirSync(join(home, ".claude"), { recursive: true });
    mkdirSync(join(home, "vault"), { recursive: true });
    mkdirSync(join(home, "Library", "Application Support", "Google", "Chrome"), {
      recursive: true,
    });

    const manager = new BotBrowserManager({ homeDir: home });
    const profileDir = manager.resolveBotProfileDir("bot_isolated");
    expect(profileDir).toBe(join(home, "bot-profiles", "bot_isolated", "chromium"));
    expect(statSync(profileDir).mode & 0o777).toBe(0o700);
    expect(profileDir.includes("Google/Chrome")).toBe(false);
    expect(profileDir.includes(".claude")).toBe(false);
    expect(profileDir.includes("vault")).toBe(false);
  });

  it("locks input immediately on CAPTCHA / Cloudflare Turnstile detection and rejects subsequent click/type", async () => {
    const db = new DatabaseSync(":memory:");
    initBotCoreSchema(db, Date.now());

    const fakePage = {
      _url: "https://example.com/challenge",
      _title: "Security Check",
      isClosed: () => false,
      url: function () {
        return this._url;
      },
      title: async function () {
        return this._title;
      },
      frames: () => [{ url: () => "https://challenges.cloudflare.com/turnstile/v0/api.js" }],
      on: () => undefined,
      evaluate: async () => ({ inputs: [], captchaWidget: true }),
      goto: async () => ({
        status: () => 403,
        headers: () => ({}),
        request: () => ({ redirectedFrom: () => null }),
      }),
      locator: () => ({
        first: () => ({ ariaSnapshot: async () => "- text: verify you are human" }),
        count: async () => 0,
      }),
      ariaSnapshot: async () => "- text: verify you are human",
      getByRef: () => ({
        count: async () => 1,
        evaluate: async () => "button:Verify",
        click: async () => {
          throw new Error("must not click while wall locked");
        },
      }),
      screenshot: async () => Buffer.from([0x89, 0x50, 0x4e, 0x47, 0, 0, 0, 0]),
    };

    const fakeContext = {
      setDefaultTimeout: () => undefined,
      setDefaultNavigationTimeout: () => undefined,
      clearPermissions: async () => undefined,
      route: async () => undefined,
      pages: () => [fakePage],
      newPage: async () => fakePage,
      close: async () => undefined,
    };

    const session = new BotBrowserSession({
      botId: "bot_wall",
      context: fakeContext as never,
      ssrfOptions: {
        resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
      },
    });

    const opened = await session.open("https://example.com/challenge");
    expect(opened.wall.detected).toBe(true);
    if (opened.wall.detected) {
      expect(opened.wall.kind).toBe("captcha");
    }
    expect(session.currentWallLock?.locked).toBe(true);

    await expect(session.click({ ref: "e1" })).rejects.toMatchObject({
      code: "browser_wall_locked",
    });
    await expect(session.type({ ref: "e2", text: "nope" })).rejects.toMatchObject({
      code: "browser_wall_locked",
    });

    await session.close();
    db.close();
  });
});

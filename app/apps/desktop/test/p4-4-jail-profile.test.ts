import { createHash } from "node:crypto";
import { mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  buildBotPartitionConfig,
  buildBwrapCommand,
  buildSeatbeltProfile,
  buildTier1JailSpec,
  buildWindowsAppContainerSpec,
  JailProfileError,
  validateJailProfileInvariants,
  verifyPinnedExecutable,
} from "../src/main/bot-computer/jail-profile";

const tempDirs: string[] = [];

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) {
      rmSync(dir, { recursive: true, force: true });
    }
  }
});

function makePin(filePath = "/usr/bin/env", sha = "a".repeat(64)) {
  return { path: filePath, realpath: filePath, sha256: sha };
}

describe("P4-4 Tier-1 Jail Profile & Partition Builder", () => {
  it("builds deny-default macOS Seatbelt profile with .agent-flow write deny and loopback proxy-only egress", () => {
    const spec = buildSeatbeltProfile({
      platform: "darwin",
      botId: "ops_bot-1",
      workspaceDir: "/Users/alice/bot-workspaces/ops_bot-1",
      proxyPort: 18443,
      executable: makePin("/usr/local/bin/desk-helper"),
      args: ["--mode", "read"],
      allowedEnv: { BOT_WORK_ID: "w1" },
    });

    expect(spec.launcher).toBe("/usr/bin/sandbox-exec");
    expect(spec.args[0]).toBe("-p");
    expect(spec.args[2]).toBe("/usr/local/bin/desk-helper");
    expect(spec.profileText).toContain("(deny default)");
    expect(spec.profileText).toContain('(deny file-write* (regex #"/\\.agent-flow(/|$)"))');
    expect(spec.profileText).toContain('(deny file-write* (regex #"/\\.git/hooks(/|$)"))');
    expect(spec.profileText).toContain(
      '(allow file-write* (subpath "/Users/alice/bot-workspaces/ops_bot-1"))',
    );
    expect(spec.profileText).toContain("(deny network*)");
    expect(spec.profileText).toContain('(allow network-outbound (remote ip "127.0.0.1:18443"))');
    expect(spec.env.PATH).toBeUndefined();
    expect(() => validateJailProfileInvariants(spec)).not.toThrow();
  });

  it("builds Linux bwrap command with unshare-all, clearenv, die-with-parent, workspace bind, and unix proxy socket", () => {
    const spec = buildBwrapCommand({
      platform: "linux",
      botId: "bot-linux",
      workspaceDir: "/var/lib/bots/bot-linux/workspace",
      proxyPort: 18443,
      proxyUnixSocketPath: "/run/user/1000/egress.sock",
      executable: makePin("/usr/bin/python3"),
      args: ["-I", "task.py"],
    });

    expect(spec.launcher).toBe("/usr/bin/bwrap");
    expect(spec.args).toContain("--unshare-all");
    expect(spec.args).toContain("--die-with-parent");
    expect(spec.args).toContain("--new-session");
    expect(spec.args).toContain("--clearenv");
    expect(spec.args).toContain("/var/lib/bots/bot-linux/workspace/.agent-flow");
    expect(spec.args).toContain("/run/user/1000/egress.sock");
    expect(() => validateJailProfileInvariants(spec)).not.toThrow();
  });

  it("builds Windows AppContainer + JobObject spec disabling internetClient and isolating .agent-flow", () => {
    const spec = buildWindowsAppContainerSpec({
      platform: "win32",
      botId: "bot-win",
      workspaceDir: "C:\\Users\\alice\\bots\\bot-win\\workspace",
      proxyPort: 18443,
      proxyNamedPipePath: "\\\\.\\pipe\\af-egress-bot-win",
      executable: makePin("C:\\Program Files\\AgentFlow\\desk-helper.exe"),
      args: ["--check"],
    });

    expect(spec.appContainer.internetClientEnabled).toBe(false);
    expect(spec.appContainer.capabilities).toEqual([]);
    expect(spec.appContainer.denySubpaths).toContain(".agent-flow");
    expect(spec.appContainer.namedPipeProxy).toBe("\\\\.\\pipe\\af-egress-bot-win");
    expect(spec.jobObject.killOnJobClose).toBe(true);
    expect(spec.jobObject.uiRestrictions).toBe(true);
    expect(() => validateJailProfileInvariants(spec)).not.toThrow();
  });

  it("rejects workspaces inside .agent-flow, non-loopback proxies, and dangerous env overrides", () => {
    expect(() =>
      buildTier1JailSpec({
        platform: "darwin",
        botId: "b1",
        workspaceDir: "/tmp/repo/.agent-flow/runs",
        proxyPort: 18443,
        executable: makePin(),
        args: [],
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      buildTier1JailSpec({
        platform: "darwin",
        botId: "b1",
        workspaceDir: "/tmp/ws",
        proxyHost: "169.254.169.254",
        proxyPort: 80,
        executable: makePin(),
        args: [],
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      buildTier1JailSpec({
        platform: "darwin",
        botId: "b1",
        workspaceDir: "/tmp/ws",
        proxyPort: 18443,
        executable: makePin(),
        args: [],
        allowedEnv: { DYLD_INSERT_LIBRARIES: "/tmp/evil.dylib" },
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      buildTier1JailSpec({
        platform: "darwin",
        botId: "b1",
        workspaceDir: "/tmp/ws",
        proxyPort: 18443,
        executable: makePin(),
        args: [],
        allowedEnv: { PATH: "/tmp/attacker-bin" },
      }),
    ).toThrow(JailProfileError);
  });

  it("verifies pinned executable realpath + SHA-256 and blocks PATH-injected or tampered binaries", () => {
    const dir = mkdtempSync(join(tmpdir(), "p4-4-pin-test-"));
    tempDirs.push(dir);
    const binPath = join(dir, "tool");
    const contents = Buffer.from("#!/bin/sh\necho ok\n", "utf8");
    writeFileSync(binPath, contents);
    const resolvedBin = realpathSync(binPath);
    const digest = createHash("sha256").update(contents).digest("hex");

    expect(() =>
      verifyPinnedExecutable({ path: binPath, realpath: resolvedBin, sha256: digest }),
    ).not.toThrow();

    const decoy = join(dir, "decoy");
    writeFileSync(decoy, contents);
    const link = join(dir, "symlink-tool");
    symlinkSync(decoy, link);
    expect(() =>
      verifyPinnedExecutable({ path: link, realpath: resolvedBin, sha256: digest }),
    ).toThrow(JailProfileError);

    writeFileSync(binPath, Buffer.from("#!/bin/sh\necho tampered\n", "utf8"));
    expect(() =>
      verifyPinnedExecutable({ path: binPath, realpath: resolvedBin, sha256: digest }),
    ).toThrow(JailProfileError);
  });

  it("builds proxy-only bot partition config with webSecurity=true, nodeIntegration=false, and _downloads confinement", () => {
    const cfg = buildBotPartitionConfig("research_1", "/tmp/ws/research_1", 19001);
    expect(cfg.partition).toBe("persist:bot-research_1");
    expect(cfg.proxyRules).toBe("http=127.0.0.1:19001;https=127.0.0.1:19001");
    expect(cfg.proxyBypassRules).toBe("<-loopback>");
    expect(cfg.downloadsDir).toBe(join("/tmp/ws/research_1", "_downloads"));
    expect(cfg.denyAllPermissions).toBe(true);
    expect(cfg.webPreferences).toEqual({
      webSecurity: true,
      nodeIntegration: false,
      contextIsolation: true,
      sandbox: true,
    });
  });

  it("guard-off falsifier: empty jail profile fails validateJailProfileInvariants across all platforms", () => {
    const darwinEmpty = buildSeatbeltProfile({
      platform: "darwin",
      botId: "b1",
      workspaceDir: "/tmp/ws",
      proxyPort: 18443,
      executable: makePin(),
      args: [],
      emptyProfileForTest: true,
    });
    expect(() => validateJailProfileInvariants(darwinEmpty)).toThrow(JailProfileError);

    const linuxEmpty = buildBwrapCommand({
      platform: "linux",
      botId: "b1",
      workspaceDir: "/tmp/ws",
      proxyPort: 18443,
      proxyUnixSocketPath: "/tmp/proxy.sock",
      executable: makePin(),
      args: [],
      emptyProfileForTest: true,
    });
    expect(() => validateJailProfileInvariants(linuxEmpty)).toThrow(JailProfileError);

    const winEmpty = buildWindowsAppContainerSpec({
      platform: "win32",
      botId: "b1",
      workspaceDir: "C:\\bots\\ws",
      proxyPort: 18443,
      proxyNamedPipePath: "\\\\.\\pipe\\af-proxy",
      executable: makePin("C:\\bots\\tool.exe"),
      args: [],
      emptyProfileForTest: true,
    });
    expect(() => validateJailProfileInvariants(winEmpty)).toThrow(JailProfileError);
  });
});

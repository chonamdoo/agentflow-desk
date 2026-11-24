import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  buildBotPartitionConfig,
  buildBwrapCommand,
  buildSeatbeltProfile,
  buildTier1JailSpec,
  buildWindowsAppContainerSpec,
  JailProfileError,
  type PinFsOps,
  type SeatbeltJailSpec,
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

function makeVirtualPin(
  filePath: string,
  bytes = Buffer.from("fake-binary", "utf8"),
): {
  pin: { path: string; realpath: string; sha256: string };
  fsOps: PinFsOps;
} {
  const sha256 = createHash("sha256").update(bytes).digest("hex");
  return {
    pin: { path: filePath, realpath: filePath, sha256 },
    fsOps: {
      realpathSync: (p: string) => p,
      readFileSync: () => bytes,
      existsSync: () => false,
    },
  };
}

describe("P4-4 Tier-1 Jail Profile & Partition Builder", () => {
  it("builds valid macOS Seatbelt profile with last-match-wins .agent-flow/.git/hooks deny, secret-read deny, pinned process-exec, and localhost proxy egress", () => {
    const { pin, fsOps } = makeVirtualPin("/usr/local/bin/desk-helper");
    const spec = buildSeatbeltProfile({
      platform: "darwin",
      botId: "ops_bot-1",
      workspaceDir: "/private/tmp/bot-workspaces/ops_bot-1",
      proxyPort: 18443,
      executable: pin,
      args: ["--mode", "read"],
      allowedEnv: { BOT_WORK_ID: "w1" },
      fsOps,
    });

    expect(spec.launcher).toBe("/usr/bin/sandbox-exec");
    expect(spec.profileText).toContain("(deny default)");
    expect(spec.profileText).toContain(
      '(allow process-exec (literal "/usr/local/bin/desk-helper"))',
    );
    expect(spec.profileText).not.toContain("(allow process-exec*)");
    expect(spec.profileText).toContain('(allow network-outbound (remote ip "localhost:18443"))');

    const allowWriteIdx = spec.profileText.indexOf(
      '(allow file-write* (subpath "/private/tmp/bot-workspaces/ops_bot-1"))',
    );
    const denyAfIdx = spec.profileText.indexOf('(deny file-write* (regex #"/\\.agent-flow(/|$)"))');
    const denyHooksIdx = spec.profileText.indexOf(
      '(deny file-write* (regex #"/\\.git/hooks(/|$)"))',
    );
    expect(allowWriteIdx).toBeGreaterThan(-1);
    expect(denyAfIdx).toBeGreaterThan(allowWriteIdx);
    expect(denyHooksIdx).toBeGreaterThan(allowWriteIdx);
    expect(() => validateJailProfileInvariants(spec)).not.toThrow();
  });

  it("executes real macOS sandbox-exec profile verifying workspace allow and .agent-flow/.git/hooks/outside/secret denial", () => {
    if (process.platform !== "darwin") {
      return;
    }
    const base = realpathSync(mkdtempSync(join(tmpdir(), "p4-4-sbx-")));
    tempDirs.push(base);
    const workspace = join(base, "ws");
    const outside = join(base, "outside");
    const fakeSsh = join(base, ".ssh");
    mkdirSync(workspace, { recursive: true });
    mkdirSync(outside, { recursive: true });
    mkdirSync(fakeSsh, { recursive: true });
    const fakeKey = join(fakeSsh, "id_rsa");
    writeFileSync(fakeKey, "PRIVATE-KEY-FIXTURE\n");

    const mkdirPath = realpathSync("/bin/mkdir");
    const mkdirPin = {
      path: mkdirPath,
      realpath: mkdirPath,
      sha256: createHash("sha256").update(readFileSync(mkdirPath)).digest("hex"),
    };
    const allowedDir = join(workspace, "work-output");
    const allowedSpec = buildSeatbeltProfile({
      platform: "darwin",
      botId: "sbx_test",
      workspaceDir: workspace,
      proxyPort: 18443,
      executable: mkdirPin,
      args: [allowedDir],
    });
    execFileSync(allowedSpec.launcher, [...allowedSpec.args], { env: allowedSpec.env });
    expect(existsSync(allowedDir)).toBe(true);

    const blockedAfSpec = buildSeatbeltProfile({
      platform: "darwin",
      botId: "sbx_test",
      workspaceDir: workspace,
      proxyPort: 18443,
      executable: mkdirPin,
      args: [join(workspace, ".agent-flow")],
    });
    expect(() =>
      execFileSync(blockedAfSpec.launcher, [...blockedAfSpec.args], {
        env: blockedAfSpec.env,
        stdio: "pipe",
      }),
    ).toThrow();
    expect(existsSync(join(workspace, ".agent-flow"))).toBe(false);

    const blockedOutsideSpec = buildSeatbeltProfile({
      platform: "darwin",
      botId: "sbx_test",
      workspaceDir: workspace,
      proxyPort: 18443,
      executable: mkdirPin,
      args: [join(outside, "escape")],
    });
    expect(() =>
      execFileSync(blockedOutsideSpec.launcher, [...blockedOutsideSpec.args], {
        env: blockedOutsideSpec.env,
        stdio: "pipe",
      }),
    ).toThrow();

    const catPath = realpathSync("/bin/cat");
    const catPin = {
      path: catPath,
      realpath: catPath,
      sha256: createHash("sha256").update(readFileSync(catPath)).digest("hex"),
    };
    const blockedSecretRead = buildSeatbeltProfile({
      platform: "darwin",
      botId: "sbx_test",
      workspaceDir: workspace,
      proxyPort: 18443,
      executable: catPin,
      args: [fakeKey],
    });
    expect(() =>
      execFileSync(blockedSecretRead.launcher, [...blockedSecretRead.args], {
        env: blockedSecretRead.env,
        stdio: "pipe",
      }),
    ).toThrow();
  });

  it("builds Linux bwrap command without root mount, forwarding clean env via --setenv and isolating .agent-flow + .git/hooks", () => {
    const { pin, fsOps } = makeVirtualPin("/usr/bin/python3");
    const spec = buildBwrapCommand({
      platform: "linux",
      botId: "bot-linux",
      workspaceDir: "/var/lib/bots/bot-linux/workspace",
      proxyPort: 18443,
      proxyUnixSocketPath: "/run/user/1000/egress.sock",
      executable: pin,
      args: ["-I", "task.py"],
      allowedEnv: { BOT_WORK_ID: "w9" },
      fsOps,
    });

    expect(spec.launcher).toBe("/usr/bin/bwrap");
    expect(spec.args).toContain("--unshare-all");
    expect(spec.args).toContain("--die-with-parent");
    expect(spec.args).toContain("--new-session");
    expect(spec.args).toContain("--clearenv");
    expect(spec.args).toContain("--setenv");
    expect(spec.args).toContain("BOT_WORK_ID");
    expect(spec.args).toContain("/var/lib/bots/bot-linux/workspace/.agent-flow");
    expect(spec.args).toContain("/var/lib/bots/bot-linux/workspace/.git/hooks");
    expect(spec.args).not.toContain("/");
    expect(() => validateJailProfileInvariants(spec)).not.toThrow();
  });

  it("builds Windows AppContainer + JobObject spec disabling internetClient and isolating .agent-flow + .git/hooks", () => {
    const { pin, fsOps } = makeVirtualPin("C:\\Program Files\\AgentFlow\\desk-helper.exe");
    const spec = buildWindowsAppContainerSpec({
      platform: "win32",
      botId: "bot-win",
      workspaceDir: "C:\\Users\\alice\\bots\\bot-win\\workspace",
      proxyPort: 18443,
      proxyNamedPipePath: "\\\\.\\pipe\\af-egress-bot-win",
      executable: pin,
      args: ["--check"],
      fsOps,
    });

    expect(spec.appContainer.internetClientEnabled).toBe(false);
    expect(spec.appContainer.capabilities).toEqual([]);
    expect(spec.appContainer.denySubpaths).toContain(".agent-flow");
    expect(spec.appContainer.denySubpaths).toContain(".git/hooks");
    expect(spec.jobObject.killOnJobClose).toBe(true);
    expect(() => validateJailProfileInvariants(spec)).not.toThrow();
  });

  it("rejects unsafe workspaces (root, homedir, .agent-flow), non-loopback proxies, and LD_/DYLD_/PROXY env overrides", () => {
    const { pin, fsOps } = makeVirtualPin("/usr/bin/env");
    for (const badWorkspace of ["/", homedir(), "/tmp/repo/.agent-flow/runs"]) {
      expect(() =>
        buildTier1JailSpec({
          platform: "darwin",
          botId: "b1",
          workspaceDir: badWorkspace,
          proxyPort: 18443,
          executable: pin,
          args: [],
          fsOps,
        }),
      ).toThrow(JailProfileError);
    }

    expect(() =>
      buildTier1JailSpec({
        platform: "darwin",
        botId: "b1",
        workspaceDir: "/tmp/ws",
        proxyHost: "169.254.169.254",
        proxyPort: 80,
        executable: pin,
        args: [],
        fsOps,
      }),
    ).toThrow(JailProfileError);

    const badEnvs: Array<Record<string, string>> = [
      { DYLD_FALLBACK_LIBRARY_PATH: "/tmp/evil" },
      { LD_AUDIT: "/tmp/evil.so" },
      { PYTHONPATH: "/tmp/evil" },
      { HTTP_PROXY: "http://evil:8080" },
      { NO_PROXY: "*" },
      { PATH: "/tmp/attacker-bin" },
    ];
    for (const badEnv of badEnvs) {
      expect(() =>
        buildTier1JailSpec({
          platform: "darwin",
          botId: "b1",
          workspaceDir: "/tmp/ws",
          proxyPort: 18443,
          executable: pin,
          args: [],
          allowedEnv: badEnv,
          fsOps,
        }),
      ).toThrow(JailProfileError);
    }
  });

  it("verifies pinned executable realpath + SHA-256 directly inside jail builders and blocks tampered/symlinked binaries", () => {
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
      buildSeatbeltProfile({
        platform: "darwin",
        botId: "b1",
        workspaceDir: join(dir, "ws"),
        proxyPort: 18443,
        executable: { path: link, realpath: resolvedBin, sha256: digest },
        args: [],
      }),
    ).toThrow(JailProfileError);

    writeFileSync(binPath, Buffer.from("#!/bin/sh\necho tampered\n", "utf8"));
    expect(() =>
      buildSeatbeltProfile({
        platform: "darwin",
        botId: "b1",
        workspaceDir: join(dir, "ws"),
        proxyPort: 18443,
        executable: { path: binPath, realpath: resolvedBin, sha256: digest },
        args: [],
      }),
    ).toThrow(JailProfileError);
  });

  it("builds proxy-only bot partition config with IPv6 brackets, all-scheme proxyRules, and WebRTC UDP leak protection", () => {
    const cfg = buildBotPartitionConfig("research_1", "/tmp/ws/research_1", 19001);
    expect(cfg.partition).toBe("persist:bot-research_1");
    expect(cfg.proxyRules).toBe("127.0.0.1:19001");
    expect(cfg.proxyBypassRules).toBe("<-loopback>");
    expect(cfg.downloadsDir).toBe(join("/tmp/ws/research_1", "_downloads"));
    expect(cfg.denyAllPermissions).toBe(true);
    expect(cfg.webrtcIPHandlingPolicy).toBe("disable_non_proxied_udp");
    expect(cfg.webPreferences).toEqual({
      webSecurity: true,
      nodeIntegration: false,
      contextIsolation: true,
      sandbox: true,
    });

    const v6 = buildBotPartitionConfig("research_v6", "/tmp/ws/v6", 19002, "::1");
    expect(v6.proxyRules).toBe("[::1]:19002");
  });

  it("guard-off falsifier: inverted Seatbelt deny/allow ordering, 127.0.0.1 syntax, root bwrap mount, or empty profile fails invariants", () => {
    const invertedSeatbelt: SeatbeltJailSpec = {
      platform: "darwin",
      launcher: "/usr/bin/sandbox-exec",
      args: [],
      env: {},
      profileText: [
        "(version 1)",
        "(deny default)",
        '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
        '(deny file-write* (regex #"/\\.git/hooks(/|$)"))',
        '(allow file-write* (subpath "/tmp/ws"))',
        "(deny network*)",
        '(allow network-outbound (remote ip "localhost:18443"))',
      ].join("\n"),
    };
    expect(() => validateJailProfileInvariants(invertedSeatbelt)).toThrow(JailProfileError);

    const badIpSeatbelt: SeatbeltJailSpec = {
      platform: "darwin",
      launcher: "/usr/bin/sandbox-exec",
      args: [],
      env: {},
      profileText: [
        "(version 1)",
        "(deny default)",
        "(allow file-read*)",
        '(deny file-read* (regex #"/.ssh"))',
        '(allow file-write* (subpath "/tmp/ws"))',
        '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
        '(deny file-write* (regex #"/\\.git/hooks(/|$)"))',
        "(deny network*)",
        '(allow network-outbound (remote ip "127.0.0.1:18443"))',
      ].join("\n"),
    };
    expect(() => validateJailProfileInvariants(badIpSeatbelt)).toThrow(JailProfileError);

    expect(() =>
      validateJailProfileInvariants({
        platform: "linux",
        launcher: "/usr/bin/bwrap",
        args: [
          "--unshare-all",
          "--die-with-parent",
          "--new-session",
          "--clearenv",
          "--ro-bind",
          "/",
          "/",
        ],
        env: {},
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      validateJailProfileInvariants({
        platform: "win32",
        executablePath: "C:\\tool.exe",
        args: [],
        env: {},
        appContainer: {
          profileName: "AgentFlow.Bot.x",
          capabilities: [],
          internetClientEnabled: false,
          workspaceWritablePath: "C:\\ws",
          denySubpaths: [],
          namedPipeProxy: "\\\\.\\pipe\\p",
        },
        jobObject: {
          killOnJobClose: true,
          activeProcessLimit: 32,
          memoryLimitBytes: 1024,
          uiRestrictions: true,
        },
      }),
    ).toThrow(JailProfileError);
  });
});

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
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  buildBotPartitionConfig,
  buildBotWorkspaceJailSpec,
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

function listenLoopback(): Promise<{ server: Server; port: number }> {
  return new Promise((resolveListen, rejectListen) => {
    const server = createServer((_req, res) => {
      res.writeHead(200);
      res.end("ok");
    });
    server.once("error", rejectListen);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address() as AddressInfo;
      resolveListen({ server, port: addr.port });
    });
  });
}

function closeServer(server: Server): Promise<void> {
  return new Promise((resolveClose) => {
    server.close(() => resolveClose());
  });
}

describe("P4-4 Tier-1 Jail Profile & Partition Builder", () => {
  it("builds strict allowlist macOS Seatbelt profile with scoped mach-lookup, allowlisted file-read*, full .git/.agent-flow deny, and localhost proxy egress", () => {
    const { pin, fsOps } = makeVirtualPin("/usr/local/bin/desk-helper");
    const spec = buildSeatbeltProfile({
      platform: "darwin",
      botId: "ops_bot-1",
      workspacesRoot: "/private/tmp/bot-workspaces",
      workspaceDir: "/private/tmp/bot-workspaces/ops_bot-1",
      proxyPort: 18443,
      executable: pin,
      args: ["--mode", "read"],
      allowedEnv: { BOT_WORK_ID: "w1", TZ: "UTC" },
      fsOps,
    });

    expect(spec.launcher).toBe("/usr/bin/sandbox-exec");
    expect(spec.gitIsolationScope).toBe("recursive_regex");
    expect(spec.profileText).toContain("(deny default)");
    expect(spec.profileText).not.toContain("(allow mach-lookup)");
    expect(spec.profileText).not.toContain("(allow file-read*)");
    expect(spec.profileText).not.toContain("(allow file-read-metadata)");
    expect(spec.profileText).not.toContain("/Library/Preferences");
    expect(spec.profileText).not.toContain("/private/var/db");
    expect(spec.profileText).toContain(
      '(allow process-exec (literal "/usr/local/bin/desk-helper"))',
    );
    expect(spec.profileText).not.toContain("(allow process-exec*)");
    expect(spec.profileText).toContain('(allow network-outbound (remote ip "localhost:18443"))');

    const allowWriteIdx = spec.profileText.indexOf(
      '(allow file-write* (subpath "/private/tmp/bot-workspaces/ops_bot-1"))',
    );
    const denyAfIdx = spec.profileText.indexOf('(deny file-write* (regex #"/\\.agent-flow(/|$)"))');
    const denyGitIdx = spec.profileText.indexOf('(deny file-write* (regex #"/\\.git(/|$)"))');
    expect(allowWriteIdx).toBeGreaterThan(-1);
    expect(denyAfIdx).toBeGreaterThan(allowWriteIdx);
    expect(denyGitIdx).toBeGreaterThan(allowWriteIdx);
    expect(() => validateJailProfileInvariants(spec)).not.toThrow();
  });

  it("executes real OS sandbox-exec on darwin verifying positive+negative fs reads/writes, .git/.agent-flow denial, and live network port allow+deny", async () => {
    expect(process.platform).toBe("darwin");
    const base = realpathSync(mkdtempSync(join(tmpdir(), "p4-4-sbx-")));
    tempDirs.push(base);
    const workspacesRoot = join(base, "workspaces");
    const workspace = join(workspacesRoot, "ws");
    const outside = join(base, "outside");
    const fakeSsh = join(base, ".ssh");
    const wsGitDir = join(workspace, ".git");
    mkdirSync(workspace, { recursive: true });
    mkdirSync(wsGitDir, { recursive: true });
    mkdirSync(outside, { recursive: true });
    mkdirSync(fakeSsh, { recursive: true });

    const allowedFile = join(workspace, "ok.txt");
    writeFileSync(allowedFile, "HELLO-WS\n");
    const wsGitConfig = join(wsGitDir, "config");
    writeFileSync(wsGitConfig, "[core]\n\tfsmonitor = false\n");
    const outsideSecret = join(outside, "secret.txt");
    writeFileSync(outsideSecret, "OUTSIDE-SECRET\n");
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
      workspacesRoot,
      workspaceDir: workspace,
      proxyPort: 18443,
      executable: mkdirPin,
      args: [allowedDir],
    });
    execFileSync(allowedSpec.launcher, [...allowedSpec.args], { env: allowedSpec.env });
    expect(existsSync(allowedDir)).toBe(true);

    for (const blockedTarget of [
      join(workspace, ".agent-flow"),
      join(wsGitDir, "hooks"),
      join(outside, "escape"),
    ]) {
      const blockedSpec = buildSeatbeltProfile({
        platform: "darwin",
        botId: "sbx_test",
        workspacesRoot,
        workspaceDir: workspace,
        proxyPort: 18443,
        executable: mkdirPin,
        args: [blockedTarget],
      });
      expect(() =>
        execFileSync(blockedSpec.launcher, [...blockedSpec.args], {
          env: blockedSpec.env,
          stdio: "pipe",
        }),
      ).toThrow();
      expect(existsSync(blockedTarget)).toBe(false);
    }

    const catPath = realpathSync("/bin/cat");
    const catPin = {
      path: catPath,
      realpath: catPath,
      sha256: createHash("sha256").update(readFileSync(catPath)).digest("hex"),
    };
    const allowedReadSpec = buildSeatbeltProfile({
      platform: "darwin",
      botId: "sbx_test",
      workspacesRoot,
      workspaceDir: workspace,
      proxyPort: 18443,
      executable: catPin,
      args: [allowedFile],
    });
    const allowedOutput = execFileSync(allowedReadSpec.launcher, [...allowedReadSpec.args], {
      env: allowedReadSpec.env,
      encoding: "utf8",
    });
    expect(allowedOutput).toBe("HELLO-WS\n");

    for (const blockedReadTarget of [outsideSecret, fakeKey, wsGitConfig]) {
      const blockedReadSpec = buildSeatbeltProfile({
        platform: "darwin",
        botId: "sbx_test",
        workspacesRoot,
        workspaceDir: workspace,
        proxyPort: 18443,
        executable: catPin,
        args: [blockedReadTarget],
      });
      expect(() =>
        execFileSync(blockedReadSpec.launcher, [...blockedReadSpec.args], {
          env: blockedReadSpec.env,
          stdio: "pipe",
        }),
      ).toThrow();
    }

    const ncPath = realpathSync("/usr/bin/nc");
    const ncPin = {
      path: ncPath,
      realpath: ncPath,
      sha256: createHash("sha256").update(readFileSync(ncPath)).digest("hex"),
    };
    const allowedServer = await listenLoopback();
    const blockedServer = await listenLoopback();
    try {
      const allowedNetSpec = buildSeatbeltProfile({
        platform: "darwin",
        botId: "sbx_net",
        workspacesRoot,
        workspaceDir: workspace,
        proxyPort: allowedServer.port,
        executable: ncPin,
        args: ["-z", "-w", "2", "127.0.0.1", String(allowedServer.port)],
      });
      expect(() =>
        execFileSync(allowedNetSpec.launcher, [...allowedNetSpec.args], {
          env: allowedNetSpec.env,
          stdio: "pipe",
        }),
      ).not.toThrow();

      const blockedNetSpec = buildSeatbeltProfile({
        platform: "darwin",
        botId: "sbx_net",
        workspacesRoot,
        workspaceDir: workspace,
        proxyPort: allowedServer.port,
        executable: ncPin,
        args: ["-z", "-w", "2", "127.0.0.1", String(blockedServer.port)],
      });
      expect(() =>
        execFileSync(blockedNetSpec.launcher, [...blockedNetSpec.args], {
          env: blockedNetSpec.env,
          stdio: "pipe",
        }),
      ).toThrow();
    } finally {
      await closeServer(allowedServer.server);
      await closeServer(blockedServer.server);
    }
  });

  it("builds Linux bwrap command recursively isolating nested .git dirs/files and .agent-flow dirs and failing closed on symlinked protected paths", () => {
    const { pin, fsOps } = makeVirtualPin("/usr/bin/python3");
    const spec = buildBwrapCommand({
      platform: "linux",
      botId: "bot-linux",
      workspacesRoot: "/var/lib/bots",
      workspaceDir: "/var/lib/bots/bot-linux/workspace",
      proxyPort: 18443,
      proxyUnixSocketPath: "/run/user/1000/egress.sock",
      executable: pin,
      args: ["-I", "task.py"],
      allowedEnv: { BOT_WORK_ID: "w9", BOT_MODE: "Basic authentication required" },
      fsOps,
    });

    expect(spec.launcher).toBe("/usr/bin/bwrap");
    expect(spec.gitIsolationScope).toBe("recursive_discovered_mounts");
    expect(spec.env.BOT_MODE).toBe("Basic authentication required");
    expect(spec.args).toContain("--unshare-all");
    expect(spec.args).toContain("--die-with-parent");
    expect(spec.args).toContain("--new-session");
    expect(spec.args).toContain("--clearenv");
    expect(spec.args).toContain("--setenv");
    expect(spec.args).toContain("BOT_WORK_ID");
    expect(spec.args).toContain("/var/lib/bots/bot-linux/workspace/.agent-flow");
    expect(spec.args).toContain("/var/lib/bots/bot-linux/workspace/.git");
    expect(spec.args).not.toContain("/");
    expect(() => validateJailProfileInvariants(spec)).not.toThrow();

    const base = realpathSync(mkdtempSync(join(tmpdir(), "p4-4-bwrap-rec-")));
    tempDirs.push(base);
    const root = join(base, "bots");
    const ws = join(root, "ws1");
    mkdirSync(join(ws, "packages", "a", ".git"), { recursive: true });
    mkdirSync(join(ws, "packages", "b"), { recursive: true });
    writeFileSync(join(ws, "packages", "b", ".git"), "gitdir: /host/.git/worktrees/b\n");
    const binPath = join(base, "helper");
    const binBytes = Buffer.from("#!/bin/sh\n", "utf8");
    writeFileSync(binPath, binBytes);
    const realBin = realpathSync(binPath);
    const binSha = createHash("sha256").update(binBytes).digest("hex");

    const recSpec = buildBwrapCommand({
      platform: "linux",
      botId: "bot-rec",
      workspacesRoot: root,
      workspaceDir: ws,
      proxyPort: 18443,
      proxyUnixSocketPath: "/run/user/1000/egress.sock",
      executable: { path: binPath, realpath: realBin, sha256: binSha },
      args: [],
    });
    const wsBindIdx = recSpec.args.indexOf("--bind");
    const nestedDirIdx = recSpec.args.indexOf(join(ws, "packages", "a", ".git"));
    const nestedFileIdx = recSpec.args.indexOf(join(ws, "packages", "b", ".git"));
    expect(nestedDirIdx).toBeGreaterThan(wsBindIdx);
    expect(recSpec.args[nestedDirIdx - 1]).toBe("--tmpfs");
    expect(nestedFileIdx).toBeGreaterThan(wsBindIdx);
    expect(recSpec.args[nestedFileIdx - 2]).toBe("--ro-bind");
    expect(recSpec.args[nestedFileIdx - 1]).toBe("/dev/null");
    expect(() => validateJailProfileInvariants(recSpec)).not.toThrow();

    const symWs = join(root, "ws-sym");
    mkdirSync(join(symWs, "sub"), { recursive: true });
    symlinkSync(join(base, "bots"), join(symWs, "sub", ".git"));
    expect(() =>
      buildBwrapCommand({
        platform: "linux",
        botId: "bot-sym",
        workspacesRoot: root,
        workspaceDir: symWs,
        proxyPort: 18443,
        proxyUnixSocketPath: "/run/user/1000/egress.sock",
        executable: { path: binPath, realpath: realBin, sha256: binSha },
        args: [],
      }),
    ).toThrowError(expect.objectContaining({ code: "E_INSECURE_PROFILE" }));

    const virtualAfSpec = buildBwrapCommand({
      platform: "linux",
      botId: "bot-nested-af",
      workspacesRoot: "/var/lib/bots",
      workspaceDir: "/var/lib/bots/ws-af",
      proxyPort: 18443,
      proxyUnixSocketPath: "/run/user/1000/egress.sock",
      executable: pin,
      args: [],
      fsOps: {
        ...fsOps,
        existsSync: (p) => p === "/var/lib/bots/ws-af",
        readdirSync: (dir) => {
          if (dir === "/var/lib/bots/ws-af") {
            return [{ name: "sub", isDirectory: () => true, isSymbolicLink: () => false }];
          }
          if (dir === "/var/lib/bots/ws-af/sub") {
            return [{ name: ".agent-flow", isDirectory: () => true, isSymbolicLink: () => false }];
          }
          return [];
        },
      },
    });
    const nestedAfIdx = virtualAfSpec.args.indexOf("/var/lib/bots/ws-af/sub/.agent-flow");
    expect(nestedAfIdx).toBeGreaterThan(virtualAfSpec.args.indexOf("--bind"));
    expect(virtualAfSpec.args[nestedAfIdx - 1]).toBe("--tmpfs");
    expect(() => validateJailProfileInvariants(virtualAfSpec)).not.toThrow();

    expect(() =>
      buildBwrapCommand({
        platform: "linux",
        botId: "bot-depth-overflow",
        workspacesRoot: "/var/lib/bots",
        workspaceDir: "/var/lib/bots/ws-deep",
        proxyPort: 18443,
        proxyUnixSocketPath: "/run/user/1000/egress.sock",
        executable: pin,
        args: [],
        maxProtectedWalkDepth: 2,
        fsOps: {
          ...fsOps,
          existsSync: (p) => p === "/var/lib/bots/ws-deep",
          readdirSync: () => [
            { name: "sub", isDirectory: () => true, isSymbolicLink: () => false },
          ],
        },
      }),
    ).toThrowError(expect.objectContaining({ code: "E_INSECURE_PROFILE" }));

    expect(() =>
      buildBwrapCommand({
        platform: "linux",
        botId: "bot-entry-overflow",
        workspacesRoot: "/var/lib/bots",
        workspaceDir: "/var/lib/bots/ws-many",
        proxyPort: 18443,
        proxyUnixSocketPath: "/run/user/1000/egress.sock",
        executable: pin,
        args: [],
        maxProtectedWalkEntries: 2,
        fsOps: {
          ...fsOps,
          existsSync: (p) => p === "/var/lib/bots/ws-many",
          readdirSync: () => [
            { name: "f1", isDirectory: () => false, isSymbolicLink: () => false },
            { name: "f2", isDirectory: () => false, isSymbolicLink: () => false },
            { name: "f3", isDirectory: () => false, isSymbolicLink: () => false },
          ],
        },
      }),
    ).toThrowError(expect.objectContaining({ code: "E_INSECURE_PROFILE" }));

    expect(() =>
      buildBwrapCommand({
        platform: "linux",
        botId: "bot-nan-depth",
        workspacesRoot: "/var/lib/bots",
        workspaceDir: "/var/lib/bots/ws-nan",
        proxyPort: 18443,
        proxyUnixSocketPath: "/run/user/1000/egress.sock",
        executable: pin,
        args: [],
        maxProtectedWalkDepth: Number.NaN,
        fsOps,
      }),
    ).toThrowError(expect.objectContaining({ code: "E_INSECURE_PROFILE" }));

    expect(() =>
      buildBwrapCommand({
        platform: "linux",
        botId: "bot-nan-entries",
        workspacesRoot: "/var/lib/bots",
        workspaceDir: "/var/lib/bots/ws-nan",
        proxyPort: 18443,
        proxyUnixSocketPath: "/run/user/1000/egress.sock",
        executable: pin,
        args: [],
        maxProtectedWalkEntries: Number.NaN,
        fsOps,
      }),
    ).toThrowError(expect.objectContaining({ code: "E_INSECURE_PROFILE" }));

    expect(() =>
      buildBwrapCommand({
        platform: "linux",
        botId: "bot-unreadable",
        workspacesRoot: "/var/lib/bots",
        workspaceDir: "/var/lib/bots/ws-unreadable",
        proxyPort: 18443,
        proxyUnixSocketPath: "/run/user/1000/egress.sock",
        executable: pin,
        args: [],
        fsOps: {
          ...fsOps,
          existsSync: (p) => p === "/var/lib/bots/ws-unreadable",
          readdirSync: () => {
            throw new Error("EACCES: permission denied");
          },
        },
      }),
    ).toThrowError(expect.objectContaining({ code: "E_INSECURE_PROFILE" }));
  });

  it("builds Windows AppContainer + JobObject spec disabling internetClient and isolating full .git + .agent-flow", () => {
    const { pin, fsOps } = makeVirtualPin("C:\\Program Files\\AgentFlow\\desk-helper.exe");
    const spec = buildWindowsAppContainerSpec({
      platform: "win32",
      botId: "bot-win",
      workspacesRoot: "C:\\Users\\alice\\bots",
      workspaceDir: "C:\\Users\\alice\\bots\\bot-win\\workspace",
      proxyPort: 18443,
      proxyNamedPipePath: "\\\\.\\pipe\\af-egress-bot-win",
      executable: pin,
      args: ["--check"],
      fsOps,
    });

    expect(spec.gitIsolationScope).toBe("acl_subpath");
    expect(spec.appContainer.internetClientEnabled).toBe(false);
    expect(spec.appContainer.capabilities).toEqual([]);
    expect(spec.appContainer.denySubpaths).toContain(".agent-flow");
    expect(spec.appContainer.denySubpaths).toContain(".git");
    expect(spec.jobObject.killOnJobClose).toBe(true);
    expect(() => validateJailProfileInvariants(spec)).not.toThrow();
  });

  it("rejects unsafe workspaces, workspaces outside root, executables inside workspace, non-loopback proxies, and non-allowlisted env keys", () => {
    const { pin, fsOps } = makeVirtualPin("/usr/bin/env");
    const badWorkspaceCases: Array<[string, string]> = [
      ["/", "/tmp/ws"],
      ["/Users", "/Users/alice"],
      [homedir(), join(homedir(), "bot1")],
      ["/tmp/bot-root", "/tmp/bot-root"],
      ["/tmp/bot-root", "/tmp/other-root/bot1"],
      ["/tmp/bot-root", "/tmp/bot-root/Library/LaunchAgents"],
      ["/tmp/bot-root", "/tmp/bot-root/.ssh"],
      ["/tmp/bot-root", "/tmp/bot-root/.git"],
      ["/tmp/bot-root", "/tmp/bot-root/repo/.agent-flow/runs"],
    ];
    for (const [workspacesRoot, workspaceDir] of badWorkspaceCases) {
      expect(() =>
        buildTier1JailSpec({
          platform: "darwin",
          botId: "b1",
          workspacesRoot,
          workspaceDir,
          proxyPort: 18443,
          executable: pin,
          args: [],
          fsOps,
        }),
      ).toThrow(JailProfileError);
    }

    const inWsPin = makeVirtualPin("/tmp/bot-root/ws1/bin/tool");
    expect(() =>
      buildTier1JailSpec({
        platform: "darwin",
        botId: "b1",
        workspacesRoot: "/tmp/bot-root",
        workspaceDir: "/tmp/bot-root/ws1",
        proxyPort: 18443,
        executable: inWsPin.pin,
        args: [],
        fsOps: inWsPin.fsOps,
      }),
    ).toThrowError(expect.objectContaining({ code: "E_INVALID_PIN" }));

    const winPin = makeVirtualPin("C:\\Tools\\helper.exe");
    const winBadCases: Array<[string, string]> = [
      ["C:\\Users", "C:\\Users\\alice"],
      ["c:\\windows", "c:\\windows\\temp"],
      ["C:\\Program Files", "C:\\Program Files\\Bot"],
      ["C:\\ProgramData", "C:\\ProgramData\\Bot"],
    ];
    for (const [wRoot, wDir] of winBadCases) {
      expect(() =>
        buildWindowsAppContainerSpec({
          platform: "win32",
          botId: "b1",
          workspacesRoot: wRoot,
          workspaceDir: wDir,
          proxyPort: 18443,
          proxyNamedPipePath: "\\\\.\\pipe\\af-win",
          executable: winPin.pin,
          args: [],
          fsOps: winPin.fsOps,
        }),
      ).toThrow(JailProfileError);
    }

    expect(() =>
      buildWindowsAppContainerSpec({
        platform: "win32",
        botId: "b1",
        workspacesRoot: "C:\\BotRoot",
        workspaceDir: "C:\\BotRoot\\junction-escape",
        proxyPort: 18443,
        proxyNamedPipePath: "\\\\.\\pipe\\af-win",
        executable: winPin.pin,
        args: [],
        fsOps: {
          existsSync: (p) => p === "C:\\BotRoot\\junction-escape",
          realpathSync: (p) => (p === "C:\\BotRoot\\junction-escape" ? "C:\\Outside\\target" : p),
          readFileSync: winPin.fsOps.readFileSync,
        },
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      buildTier1JailSpec({
        platform: "darwin",
        botId: "b1",
        workspacesRoot: "/tmp/bot-root",
        workspaceDir: "/tmp/bot-root/ws1",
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
      { GIT_CONFIG_PARAMETERS: "'core.fsmonitor=evil'" },
      { SSL_CERT_FILE: "/tmp/rogue-ca.pem" },
      { NODE_EXTRA_CA_CERTS: "/tmp/rogue-ca.pem" },
      { JAVA_TOOL_OPTIONS: "-javaagent:/tmp/evil.jar" },
      { HTTP_PROXY: "http://evil:8080" },
      { NO_PROXY: "*" },
      { PATH: "/tmp/attacker-bin" },
      { BOT_API_KEY: "not-even-secret-shaped" },
      { BOT_AUTH_TOKEN: "plain" },
      { BOT_WORK_ID: "sk-ant-api03-1234567890abcdef1234" },
      { BOT_NOTE: "ghp_1234567890abcdefghij123456" },
      { BOT_REF: "AKIAIOSFODNN7EXAMPLE" },
      {
        BOT_CTX:
          "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
      },
      { BOT_URL: "https://alice:hunter2@db.example.com/app" },
      { BOT_HEADER: "Bearer secret_token_12345678" },
      { BOT_BASIC: "Basic dXNlcjpwYXNz" },
      { BOT_COMMA: "Bearer abcd1234efgh5678ijkl," },
      { BOT_JSON: '{"auth":"Bearer abcd1234efgh5678ijkl"}' },
      { BOT_CAP: "af_cap_1234567890abcdef" },
      { BOT_PEM: "-----BEGIN RSA PRIVATE KEY-----" },
    ];
    for (const badEnv of badEnvs) {
      expect(() =>
        buildTier1JailSpec({
          platform: "darwin",
          botId: "b1",
          workspacesRoot: "/tmp/bot-root",
          workspaceDir: "/tmp/bot-root/ws1",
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
    const dir = realpathSync(mkdtempSync(join(tmpdir(), "p4-4-pin-test-")));
    tempDirs.push(dir);
    const binDir = join(dir, "bin");
    const workspacesRoot = join(dir, "workspaces");
    const wsDir = join(workspacesRoot, "ws");
    mkdirSync(binDir, { recursive: true });
    mkdirSync(wsDir, { recursive: true });

    const binPath = join(binDir, "tool");
    const contents = Buffer.from("#!/bin/sh\necho ok\n", "utf8");
    writeFileSync(binPath, contents);
    const resolvedBin = realpathSync(binPath);
    const digest = createHash("sha256").update(contents).digest("hex");

    expect(() =>
      verifyPinnedExecutable({ path: binPath, realpath: resolvedBin, sha256: digest }),
    ).not.toThrow();

    const decoy = join(binDir, "decoy");
    writeFileSync(decoy, contents);
    const link = join(binDir, "symlink-tool");
    symlinkSync(decoy, link);
    expect(() =>
      buildSeatbeltProfile({
        platform: "darwin",
        botId: "b1",
        workspacesRoot,
        workspaceDir: wsDir,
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
        workspacesRoot,
        workspaceDir: wsDir,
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

    const v6 = buildBotPartitionConfig("research_v6", "/tmp/ws/v6", 19002, "::1", "/tmp/ws");
    expect(v6.proxyRules).toBe("[::1]:19002");

    expect(() => buildBotPartitionConfig("bad1", "relative/ws", 19001)).toThrow(JailProfileError);
    expect(() => buildBotPartitionConfig("bad2", "/Users", 19001)).toThrow(JailProfileError);
    expect(() =>
      buildBotPartitionConfig("bad3", "/tmp/other/ws", 19001, "127.0.0.1", "/tmp/ws"),
    ).toThrow(JailProfileError);
  });

  it("guard-off falsifier: unrestricted mach-lookup/file-read*/metadata, inverted Seatbelt ordering, 127.0.0.1 syntax, bwrap --bind-try root or non-tmpfs .git, or missing .git deny fails invariants", () => {
    const badMachSeatbelt: SeatbeltJailSpec = {
      platform: "darwin",
      launcher: "/usr/bin/sandbox-exec",
      args: [],
      env: {},
      gitIsolationScope: "recursive_regex",
      profileText: [
        "(version 1)",
        "(deny default)",
        "(allow mach-lookup)",
        '(allow file-write* (subpath "/tmp/ws"))',
        '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
        '(deny file-write* (regex #"/\\.git(/|$)"))',
        "(deny network*)",
        '(allow network-outbound (remote ip "localhost:18443"))',
      ].join("\n"),
    };
    expect(() => validateJailProfileInvariants(badMachSeatbelt)).toThrow(JailProfileError);

    const broadReadSeatbelt: SeatbeltJailSpec = {
      platform: "darwin",
      launcher: "/usr/bin/sandbox-exec",
      args: [],
      env: {},
      gitIsolationScope: "recursive_regex",
      profileText: [
        "(version 1)",
        "(deny default)",
        "(allow file-read*)",
        '(allow file-write* (subpath "/tmp/ws"))',
        '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
        '(deny file-write* (regex #"/\\.git(/|$)"))',
        "(deny network*)",
        '(allow network-outbound (remote ip "localhost:18443"))',
      ].join("\n"),
    };
    expect(() => validateJailProfileInvariants(broadReadSeatbelt)).toThrow(JailProfileError);

    const broadMetadataSeatbelt: SeatbeltJailSpec = {
      platform: "darwin",
      launcher: "/usr/bin/sandbox-exec",
      args: [],
      env: {},
      gitIsolationScope: "recursive_regex",
      profileText: [
        "(version 1)",
        "(deny default)",
        "(allow file-read-metadata)",
        '(allow file-write* (subpath "/tmp/ws"))',
        '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
        '(deny file-write* (regex #"/\\.git(/|$)"))',
        "(deny network*)",
        '(allow network-outbound (remote ip "localhost:18443"))',
      ].join("\n"),
    };
    expect(() => validateJailProfileInvariants(broadMetadataSeatbelt)).toThrow(JailProfileError);

    const invertedSeatbelt: SeatbeltJailSpec = {
      platform: "darwin",
      launcher: "/usr/bin/sandbox-exec",
      args: [],
      env: {},
      gitIsolationScope: "recursive_regex",
      profileText: [
        "(version 1)",
        "(deny default)",
        '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
        '(deny file-write* (regex #"/\\.git(/|$)"))',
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
      gitIsolationScope: "recursive_regex",
      profileText: [
        "(version 1)",
        "(deny default)",
        '(allow file-write* (subpath "/tmp/ws"))',
        '(deny file-write* (regex #"/\\.agent-flow(/|$)"))',
        '(deny file-write* (regex #"/\\.git(/|$)"))',
        "(deny network*)",
        '(allow network-outbound (remote ip "127.0.0.1:18443"))',
      ].join("\n"),
    };
    expect(() => validateJailProfileInvariants(badIpSeatbelt)).toThrow(JailProfileError);

    expect(() =>
      validateJailProfileInvariants({
        platform: "linux",
        launcher: "/usr/bin/bwrap",
        gitIsolationScope: "recursive_discovered_mounts",
        args: [
          "--unshare-all",
          "--die-with-parent",
          "--new-session",
          "--clearenv",
          "--bind-try",
          "/",
          "/",
          "--tmpfs",
          "/ws/.agent-flow",
          "--tmpfs",
          "/ws/.git",
        ],
        env: {},
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      validateJailProfileInvariants({
        platform: "linux",
        launcher: "/usr/bin/bwrap",
        gitIsolationScope: "recursive_discovered_mounts",
        args: [
          "--unshare-all",
          "--die-with-parent",
          "--new-session",
          "--clearenv",
          "--tmpfs",
          "/ws/.agent-flow",
          "--bind",
          "/ws/.git",
          "/ws/.git",
        ],
        env: {},
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      validateJailProfileInvariants({
        platform: "linux",
        launcher: "/usr/bin/bwrap",
        gitIsolationScope: "recursive_discovered_mounts",
        args: [
          "--unshare-all",
          "--die-with-parent",
          "--new-session",
          "--clearenv",
          "--tmpfs",
          "/ws/.agent-flow",
          "--tmpfs",
          "/ws/.git",
          "--bind",
          "/ws",
          "/ws",
        ],
        env: {},
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      validateJailProfileInvariants({
        platform: "linux",
        launcher: "/usr/bin/bwrap",
        gitIsolationScope: "recursive_discovered_mounts",
        args: [
          "--unshare-all",
          "--die-with-parent",
          "--new-session",
          "--clearenv",
          "--tmpfs",
          "/ws/.agent-flow",
          "--tmpfs",
          "/ws/.git",
          "--bind",
          "/ws",
          "/ws",
          "--tmpfs",
          "/ws/sub/.agent-flow",
          "--tmpfs",
          "/ws/sub/.git",
        ],
        env: {},
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      validateJailProfileInvariants({
        platform: "linux",
        launcher: "/usr/bin/bwrap",
        gitIsolationScope: "recursive_discovered_mounts",
        args: [
          "--unshare-all",
          "--die-with-parent",
          "--new-session",
          "--clearenv",
          "--bind",
          "/ws",
          "/ws",
          "--tmpfs",
          "/ws/.agent-flow",
          "--tmpfs",
          "/ws/.git",
          "--ro-bind",
          "/ws",
          "/ws",
          "--tmpfs",
          "/ws/sub/.git",
        ],
        env: {},
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      validateJailProfileInvariants({
        platform: "linux",
        launcher: "/usr/bin/bwrap",
        gitIsolationScope: "recursive_discovered_mounts",
        args: [
          "--unshare-all",
          "--die-with-parent",
          "--new-session",
          "--clearenv",
          "--bind",
          "/ws",
          "/ws",
          "--tmpfs",
          "/ws/.agent-flow",
          "--tmpfs",
          "/ws/.git",
          "--tmpfs",
          "/ws/packages/.git",
          "--bind",
          "/ws/packages",
          "/ws/packages",
        ],
        env: {},
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      validateJailProfileInvariants({
        platform: "linux",
        launcher: "/usr/bin/bwrap",
        gitIsolationScope: "recursive_discovered_mounts",
        args: [
          "--unshare-all",
          "--die-with-parent",
          "--new-session",
          "--clearenv",
          "--bind",
          "/ws",
          "/ws",
          "--tmpfs",
          "/ws/.agent-flow",
          "--tmpfs",
          "/ws/.git",
          "--ro-bind",
          "/ws/.git",
          "/tmp/exfil",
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
        gitIsolationScope: "acl_subpath",
        appContainer: {
          profileName: "AgentFlow.Bot.x",
          capabilities: [],
          internetClientEnabled: false,
          workspaceWritablePath: "C:\\ws",
          denySubpaths: [".agent-flow"],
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

  it("rejects mountPlan readOnlySubpaths and blockedSubpaths outside workspace on bwrap and Seatbelt", () => {
    const { pin, fsOps } = makeVirtualPin("/usr/local/bin/bot-tool");
    expect(() =>
      buildBwrapCommand({
        platform: "linux",
        botId: "b1",
        workspacesRoot: "/tmp/bot-root",
        workspaceDir: "/tmp/bot-root/ws1",
        proxyPort: 18443,
        proxyUnixSocketPath: "/run/af/proxy.sock",
        executable: pin,
        args: [],
        fsOps,
        mountPlan: { readOnlySubpaths: ["/Users/victim/.ssh"] },
      }),
    ).toThrow(JailProfileError);

    expect(() =>
      buildSeatbeltProfile({
        platform: "darwin",
        botId: "b1",
        workspacesRoot: "/tmp/bot-root",
        workspaceDir: "/tmp/bot-root/ws1",
        proxyPort: 18443,
        executable: pin,
        args: [],
        fsOps,
        mountPlan: { blockedSubpaths: ["/etc/passwd"] },
      }),
    ).toThrow(JailProfileError);

    const bwrapOk = buildBwrapCommand({
      platform: "linux",
      botId: "b1",
      workspacesRoot: "/tmp/bot-root",
      workspaceDir: "/tmp/bot-root/ws1",
      proxyPort: 18443,
      proxyUnixSocketPath: "/run/af/proxy.sock",
      executable: pin,
      args: [],
      fsOps,
      mountPlan: {
        readOnlySubpaths: ["/tmp/bot-root/ws1/skills"],
        blockedSubpaths: ["/tmp/bot-root/ws1/secrets"],
      },
    });
    expect(bwrapOk.args).toContain("/tmp/bot-root/ws1/skills");
    expect(bwrapOk.args).toContain("/tmp/bot-root/ws1/secrets");

    const wsSpec = buildBotWorkspaceJailSpec({
      platform: "darwin",
      botId: "b1",
      workspacesRoot: "/tmp/bot-root",
      workspaceDir: "/tmp/bot-root/ws1",
      proxyPort: 18443,
      executable: pin,
      args: [],
      fsOps,
    });
    expect(wsSpec.platform).toBe("darwin");
    if (wsSpec.platform === "darwin") {
      expect(wsSpec.profileText).toContain("/tmp/bot-root/ws1/skills");
      expect(wsSpec.profileText).toContain("/tmp/bot-root/ws1/.vault");
    }

    const winPin = makeVirtualPin("C:\\Program Files\\AF\\tool.exe");
    const winSpec = buildWindowsAppContainerSpec({
      platform: "win32",
      botId: "b1",
      workspacesRoot: "C:\\AF\\bots",
      workspaceDir: "C:\\AF\\bots\\ws1",
      proxyPort: 18443,
      proxyNamedPipePath: "\\\\.\\pipe\\af-bot-proxy",
      executable: winPin.pin,
      args: [],
      fsOps: winPin.fsOps,
      mountPlan: {
        readOnlySubpaths: ["C:\\AF\\bots\\ws1\\skills"],
        blockedSubpaths: ["C:\\AF\\bots\\ws1\\.vault"],
      },
    });
    expect(winSpec.appContainer.readOnlySubpaths).toContain("C:/AF/bots/ws1/skills");
    expect(winSpec.appContainer.denySubpaths).toContain("C:/AF/bots/ws1/.vault");
  });
});

import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

const desktopRoot = resolve(import.meta.dirname, "..");
const checkScript = join(desktopRoot, "scripts", "check-mac-signature.sh");
const releaseScript = join(desktopRoot, "scripts", "release-mac.sh");
const entitlementsPath = join(desktopRoot, "build", "entitlements.mac.plist");

const EXPECTED_S31_ENTITLEMENTS = [
  "com.apple.security.cs.allow-jit",
  "com.apple.security.cs.allow-unsigned-executable-memory",
  "com.apple.security.cs.disable-library-validation",
  "com.apple.security.device.audio-input",
];

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function runCmd(
  command: string,
  args: string[],
  opts: { env?: NodeJS.ProcessEnv; cwd?: string } = {},
) {
  return spawnSync(command, args, {
    encoding: "utf8",
    env: opts.env ?? process.env,
    cwd: opts.cwd,
  });
}

function createSignedDummyApp(
  root: string,
  options: {
    signWithHardenedRuntime?: boolean;
    includeEntitlements?: boolean;
    injectUnsignedMachO?: boolean;
    includeAf?: boolean;
    unsignedAf?: boolean;
  } = {},
): string {
  const {
    signWithHardenedRuntime = true,
    includeEntitlements = true,
    injectUnsignedMachO = false,
    includeAf = true,
    unsignedAf = false,
  } = options;

  const appDir = join(root, "AgentFlow Desk.app");
  const macosDir = join(appDir, "Contents", "MacOS");
  const resourcesDir = join(appDir, "Contents", "Resources");
  const spawnHelperDir = join(
    resourcesDir,
    "app",
    "node_modules",
    "node-pty",
    "prebuilds",
    "darwin-arm64",
  );
  const binDir = join(resourcesDir, "bin");

  mkdirSync(macosDir, { recursive: true });
  mkdirSync(spawnHelperDir, { recursive: true });
  mkdirSync(binDir, { recursive: true });

  const infoPlist = [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
    '<plist version="1.0"><dict>',
    "<key>CFBundleExecutable</key><string>AgentFlow Desk</string>",
    "<key>CFBundleIdentifier</key><string>io.github.chonamdoo.agentflow-desk</string>",
    "<key>CFBundleName</key><string>AgentFlow Desk</string>",
    "<key>CFBundlePackageType</key><string>APPL</string>",
    "<key>CFBundleShortVersionString</key><string>0.7.9</string>",
    "</dict></plist>",
  ].join("\n");
  writeFileSync(join(appDir, "Contents", "Info.plist"), infoPlist);

  const mainBin = join(macosDir, "AgentFlow Desk");
  const helperBin = join(spawnHelperDir, "spawn-helper");
  copyFileSync("/usr/bin/true", mainBin);
  copyFileSync("/usr/bin/true", helperBin);
  chmodSync(mainBin, 0o755);
  chmodSync(helperBin, 0o755);

  const signBinary = (target: string, withEntitlements: boolean) => {
    const args = ["--force", "-s", "-"];
    if (signWithHardenedRuntime) args.push("--options", "runtime");
    if (withEntitlements) args.push("--entitlements", entitlementsPath);
    args.push(target);
    const res = runCmd("codesign", args);
    expect(res.status, res.stderr).toBe(0);
  };

  signBinary(helperBin, includeEntitlements);

  if (includeAf) {
    const afBin = join(binDir, "af");
    copyFileSync("/usr/bin/true", afBin);
    chmodSync(afBin, 0o755);
    symlinkSync("af", join(binDir, "afx"));
    if (unsignedAf) {
      const stripRes = runCmd("codesign", ["--remove-signature", afBin]);
      expect(stripRes.status, stripRes.stderr).toBe(0);
    } else {
      signBinary(afBin, includeEntitlements);
    }
  }

  signBinary(appDir, includeEntitlements);

  if (injectUnsignedMachO) {
    const rogue = join(resourcesDir, "app", "unsigned-helper");
    mkdirSync(join(resourcesDir, "app"), { recursive: true });
    copyFileSync("/usr/bin/true", rogue);
    chmodSync(rogue, 0o644);
    const stripRes = runCmd("codesign", ["--remove-signature", rogue]);
    expect(stripRes.status, stripRes.stderr).toBe(0);
  }

  return appDir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M5 C26 macOS signing, entitlements, and notarization scripts", () => {
  it("enforces exact S31 entitlement set and hardened runtime config without inline credentials", async () => {
    const plist = readFileSync(entitlementsPath, "utf8");
    const keys = Array.from(plist.matchAll(/<key>([^<]+)<\/key>/g), (m) => m[1]);
    expect(keys.sort()).toEqual([...EXPECTED_S31_ENTITLEMENTS].sort());

    const configFile = "../electron-builder.config.mjs";
    const configModule = (await import(configFile)) as {
      default: {
        mac: {
          hardenedRuntime: boolean;
          gatekeeperAssess: boolean;
          entitlements: string;
          entitlementsInherit: string;
        };
      };
    };
    expect(configModule.default.mac.hardenedRuntime).toBe(true);
    expect(configModule.default.mac.gatekeeperAssess).toBe(false);
    expect(configModule.default.mac.entitlements).toBe("build/entitlements.mac.plist");
    expect(configModule.default.mac.entitlementsInherit).toBe("build/entitlements.mac.plist");
  });

  it("check-mac-signature.sh verifies signed ad-hoc .app including bundled af and fails when an unsigned Mach-O or missing hardened runtime is injected", () => {
    if (process.platform !== "darwin") return;

    const okDir = makeTempDir("afdesk-c26-ok-");
    const okApp = createSignedDummyApp(okDir);
    const okRes = runCmd("bash", [checkScript, okApp]);
    expect(okRes.status, `${okRes.stdout}\n${okRes.stderr}`).toBe(0);
    expect(okRes.stdout).toContain("All macOS signing checks passed");

    const copiedAfDir = makeTempDir("afdesk-c26-af-copy-");
    const copiedAf = join(copiedAfDir, "af");
    copyFileSync(join(okApp, "Contents", "Resources", "bin", "af"), copiedAf);
    chmodSync(copiedAf, 0o755);
    const verifyCopy = runCmd("codesign", ["--verify", "--strict", "--verbose=2", copiedAf]);
    expect(verifyCopy.status, verifyCopy.stderr).toBe(0);

    const unsignedDir = makeTempDir("afdesk-c26-unsigned-");
    const unsignedApp = createSignedDummyApp(unsignedDir, { injectUnsignedMachO: true });
    const unsignedRes = runCmd("bash", [checkScript, unsignedApp]);
    expect(unsignedRes.status).not.toBe(0);
    expect(`${unsignedRes.stdout}\n${unsignedRes.stderr}`).toMatch(
      /unsigned-helper|without a valid signature|sealed resource|invalid/i,
    );

    const noRuntimeDir = makeTempDir("afdesk-c26-noruntime-");
    const noRuntimeApp = createSignedDummyApp(noRuntimeDir, { signWithHardenedRuntime: false });
    const noRuntimeRes = runCmd("bash", [checkScript, noRuntimeApp]);
    expect(noRuntimeRes.status).not.toBe(0);
    expect(`${noRuntimeRes.stdout}\n${noRuntimeRes.stderr}`).toMatch(/hardened runtime/i);

    const noEntDir = makeTempDir("afdesk-c26-noent-");
    const noEntApp = createSignedDummyApp(noEntDir, { includeEntitlements: false });
    const noEntRes = runCmd("bash", [checkScript, noEntApp]);
    expect(noEntRes.status).not.toBe(0);
    expect(`${noEntRes.stdout}\n${noEntRes.stderr}`).toMatch(/entitlement .* is missing/i);

    const unsignedAfDir = makeTempDir("afdesk-c26-unsigned-af-");
    const unsignedAfApp = createSignedDummyApp(unsignedAfDir, { unsignedAf: true });
    const unsignedAfRes = runCmd("bash", [checkScript, unsignedAfApp]);
    expect(unsignedAfRes.status).not.toBe(0);
    expect(`${unsignedAfRes.stdout}\n${unsignedAfRes.stderr}`).toMatch(
      /bundled af signature is invalid|without a valid signature|not validly signed/i,
    );
  });

  it("release-mac.sh --dry-run plans notarytool + stapler using keychain profile only and leaks zero secret env values", () => {
    const dir = makeTempDir("afdesk-c26-release-");
    const dmg = join(dir, "AgentFlow-Desk-0.7.9-arm64.dmg");
    const zip = join(dir, "AgentFlow-Desk-0.7.9-arm64.zip");
    writeFileSync(dmg, "fake-dmg");
    writeFileSync(zip, "fake-zip");

    const fakeSecrets = {
      CSC_LINK: "FAKE_SECRET_CSC_LINK_987654",
      CSC_KEY_PASSWORD: "FAKE_SECRET_CSC_KEY_PASS_111222",
      APPLE_ID: "secret-apple-id@example.invalid",
      APPLE_APP_SPECIFIC_PASSWORD: "FAKE_SECRET_APPLE_APP_PASS_333444",
      APPLE_TEAM_ID: "FAKE_SECRET_TEAM_555666",
      NOTARY_PASSWORD: "FAKE_SECRET_NOTARY_PASS_777888",
      KEYCHAIN_PASSWORD: "FAKE_SECRET_KEYCHAIN_PASS_999000",
      GITHUB_TOKEN: "ghp_FAKE_SECRET_TOKEN_AABBCC",
    };

    const res = runCmd("sh", [releaseScript, "--dry-run", "afdesk-notary-profile", dmg, zip], {
      env: { ...process.env, ...fakeSecrets },
    });
    expect(res.status, `${res.stdout}\n${res.stderr}`).toBe(0);

    const combined = `${res.stdout}\n${res.stderr}`;
    expect(combined).toContain("xcrun notarytool submit");
    expect(combined).toContain("--keychain-profile afdesk-notary-profile");
    expect(combined).toContain("--wait");
    expect(combined).toContain(`xcrun stapler staple ${dmg}`);
    expect(combined).toContain(`xcrun stapler validate ${dmg}`);
    expect(combined).not.toContain(`xcrun stapler staple ${zip}`);

    for (const secretValue of Object.values(fakeSecrets)) {
      expect(combined).not.toContain(secretValue);
    }
  });

  it("release-mac.sh rejects credential flags, unsafe profile names, missing files, and unsupported extensions", () => {
    const dir = makeTempDir("afdesk-c26-reject-");
    const dmg = join(dir, "AgentFlow-Desk-0.7.9-arm64.dmg");
    const txt = join(dir, "notes.txt");
    const appDir = join(dir, "AgentFlow Desk.app");
    writeFileSync(dmg, "fake-dmg");
    writeFileSync(txt, "not-an-artifact");
    mkdirSync(appDir, { recursive: true });

    const badInvocations: string[][] = [
      ["--dry-run", "--password", "secret123", "my-profile", dmg],
      ["--dry-run", "--password=secret123", "my-profile", dmg],
      ["--dry-run", "--unknown-secret=secret123", "my-profile", dmg],
      ["--dry-run", "my-profile", "--trailing-secret=secret123", dmg],
      ["--dry-run", "--apple-id", "a@b.com", "my-profile", dmg],
      ["--dry-run", "--team-id", "TEAM123", "my-profile", dmg],
      ["--dry-run", "--p12", "/tmp/cert.p12", "my-profile", dmg],
      ["--dry-run", "-p", "secret123", "my-profile", dmg],
      ["--dry-run", "bad profile name", dmg],
      ["--dry-run", "my-profile", join(dir, "does-not-exist.dmg")],
      ["--dry-run", "my-profile", txt],
      ["--dry-run", "my-profile", appDir],
      ["--dry-run", "my-profile"],
    ];

    for (const args of badInvocations) {
      const res = runCmd("sh", [releaseScript, ...args]);
      expect(res.status, `Expected exit 2 for args: ${args.join(" ")}`).toBe(2);
      expect(`${res.stdout}\n${res.stderr}`).not.toContain("secret123");
    }
  });

  it("release-mac.sh scrubs credential env vars and invokes notarytool submit + stapler staple/validate", () => {
    const dir = makeTempDir("afdesk-c26-xcrun-");
    const spacedDir = join(dir, "AgentFlow Desk Release");
    mkdirSync(spacedDir, { recursive: true });
    const dmg = join(spacedDir, "AgentFlow Desk-0.7.9-arm64.dmg");
    const logFile = join(dir, "xcrun-calls.log");
    const envLeakFile = join(dir, "xcrun-env.log");
    const fakeXcrun = join(dir, "fake-xcrun");
    writeFileSync(dmg, "fake-dmg");
    writeFileSync(
      fakeXcrun,
      [
        "#!/bin/sh",
        `printf '%s\\n' "$*" >> "${logFile}"`,
        `printf 'APPLE_APP_SPECIFIC_PASSWORD=%s\\nCSC_KEY_PASSWORD=%s\\nGITHUB_TOKEN=%s\\n' "\${APPLE_APP_SPECIFIC_PASSWORD:-}" "\${CSC_KEY_PASSWORD:-}" "\${GITHUB_TOKEN:-}" > "${envLeakFile}"`,
        "exit 0",
      ].join("\n"),
    );
    chmodSync(fakeXcrun, 0o755);

    const res = runCmd("sh", [releaseScript, "afdesk-profile", dmg], {
      env: {
        ...process.env,
        AFDESK_XCRUN_BIN: fakeXcrun,
        APPLE_APP_SPECIFIC_PASSWORD: "SHOULD_BE_SCRUBBED_1",
        CSC_KEY_PASSWORD: "SHOULD_BE_SCRUBBED_2",
        GITHUB_TOKEN: "SHOULD_BE_SCRUBBED_3",
      },
    });
    expect(res.status, `${res.stdout}\n${res.stderr}`).toBe(0);
    const calls = readFileSync(logFile, "utf8").trim().split("\n");
    expect(calls).toEqual([
      `notarytool submit ${dmg} --keychain-profile afdesk-profile --wait`,
      `stapler staple ${dmg}`,
      `stapler validate ${dmg}`,
    ]);
    const childEnv = readFileSync(envLeakFile, "utf8");
    expect(childEnv).not.toContain("SHOULD_BE_SCRUBBED");
  });
});

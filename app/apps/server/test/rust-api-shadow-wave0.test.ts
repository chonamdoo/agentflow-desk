import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import { startServer } from "../src/server";
import type { RunningServer } from "../src/server-types";
import {
  BOOTHOLD_CASSETTE_PATH,
  buildRustWorkspace,
  countCassetteCases,
  createTokenFile,
  loadBootHoldBlockedCases,
  type RustServerHandle,
  runShadowVerifier,
  sendRawRequest,
  spawnRustCandidate,
  TOKEN,
  WAVE0_CASSETTE_PATH,
} from "./helpers/rust-api-shadow-harness";

describe("Wave 0 Rust Strangler Fig shadow differential parity", () => {
  const rustHandles: RustServerHandle[] = [];
  let dataDir: string | undefined;
  let tokenFile: string | undefined;
  let tsServer: RunningServer | undefined;

  beforeAll(async () => {
    await buildRustWorkspace();
    dataDir = mkdtempSync(join(tmpdir(), "afdesk-rust-shadow-w0-"));
    tokenFile = createTokenFile(dataDir);
    tsServer = await startServer({
      port: 0,
      dataDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      afdeskFlags: { headlessHost: false },
    });
  }, 120_000);

  afterEach(async () => {
    while (rustHandles.length > 0) {
      const handle = rustHandles.pop();
      if (handle) await handle.stop();
    }
  });

  afterAll(async () => {
    while (rustHandles.length > 0) {
      const handle = rustHandles.pop();
      if (handle) await handle.stop();
    }
    if (tsServer) {
      await tsServer.close({ stopRunner: false });
      tsServer = undefined;
    }
    if (dataDir) {
      rmSync(dataDir, { recursive: true, force: true });
      dataDir = undefined;
      tokenFile = undefined;
    }
  });

  it("achieves 100% differential parity across Wave 0 HTTP, headers, WS, and proxy routes", async () => {
    if (!tsServer || !tokenFile) {
      throw new Error("TS legacy server or token file was not initialized");
    }
    expect(countCassetteCases(WAVE0_CASSETTE_PATH)).toBe(15);
    const rust = await spawnRustCandidate({
      version: CODEDEN_VERSION,
      legacyUpstream: tsServer.url,
      tokenFile,
      handles: rustHandles,
    });
    const { exitCode, report } = await runShadowVerifier({
      legacyUrl: tsServer.url,
      candidateUrl: rust.url,
      cassettePath: WAVE0_CASSETTE_PATH,
      tokenFile,
    });

    expect(exitCode).toBe(0);
    expect(report.ok).toBe(true);
    expect(report.total).toBe(15);
    expect(report.matched).toBe(15);
    expect(report.mismatched).toBe(0);
    expect(report.mismatches).toEqual([]);
  });

  it("detects a version mutant with non-zero exit, exact mismatched=1, and SHA-256 fingerprint", async () => {
    if (!tsServer || !tokenFile) {
      throw new Error("TS legacy server or token file was not initialized");
    }
    const mutant = await spawnRustCandidate({
      version: "0.0.0-mutant",
      legacyUpstream: tsServer.url,
      tokenFile,
      handles: rustHandles,
    });
    const { exitCode, report } = await runShadowVerifier({
      legacyUrl: tsServer.url,
      candidateUrl: mutant.url,
      cassettePath: WAVE0_CASSETTE_PATH,
      tokenFile,
    });

    expect(exitCode).toBe(1);
    expect(report.ok).toBe(false);
    expect(report.mismatched).toBe(1);
    const versionMismatch = report.mismatches.find((m) => m.path === "$.version");
    expect(versionMismatch).toBeDefined();
    expect(versionMismatch?.fingerprint).toMatch(/^[0-9a-f]{64}$/);
  });

  it("matches body limits (413 vs POST /api/sessions) and rejects non-ASCII Origin", async () => {
    if (!tsServer || !tokenFile || !dataDir) {
      throw new Error("TS legacy server or temp workspace was not initialized");
    }
    const rust = await spawnRustCandidate({
      version: CODEDEN_VERSION,
      legacyUpstream: tsServer.url,
      tokenFile,
      handles: rustHandles,
    });

    const overOneMib = "x".repeat(1024 * 1024 + 1);
    const bodyLimitCassette = join(dataDir, "body-limit-cassette.jsonl");
    const cases = [
      JSON.stringify({
        kind: "http",
        id: "body-limit-normal-413",
        method: "POST",
        path: "/api/host/resume",
        headers: {},
        auth: "bearer",
        body: JSON.stringify({ pad: overOneMib }),
        volatile: {},
      }),
      JSON.stringify({
        kind: "http",
        id: "body-limit-sessions-over-1mib",
        method: "POST",
        path: "/api/sessions",
        headers: {},
        auth: "bearer",
        body: JSON.stringify({ projectId: "missing", prompt: overOneMib }),
        volatile: {},
      }),
    ];
    writeFileSync(bodyLimitCassette, `${cases.join("\n")}\n`, "utf8");

    const { exitCode, report } = await runShadowVerifier({
      legacyUrl: tsServer.url,
      candidateUrl: rust.url,
      cassettePath: bodyLimitCassette,
      tokenFile,
    });
    expect(exitCode).toBe(0);
    expect(report.ok).toBe(true);
    expect(report.total).toBe(2);
    expect(report.matched).toBe(2);
    expect(report.mismatched).toBe(0);

    const buildNonAsciiOriginReq = (port: number) =>
      Buffer.concat([
        Buffer.from(
          `GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nAuthorization: Bearer ${TOKEN}\r\nOrigin: http://`,
        ),
        Buffer.from([0x80]),
        Buffer.from("evil.example\r\nConnection: close\r\n\r\n"),
      ]);

    const legacyRaw = await sendRawRequest(tsServer.port, buildNonAsciiOriginReq(tsServer.port));
    const candidateRaw = await sendRawRequest(rust.port, buildNonAsciiOriginReq(rust.port));
    expect(legacyRaw.statusLine).toMatch(/^HTTP\/1\.1 403 /);
    expect(candidateRaw.statusLine).toMatch(/^HTTP\/1\.1 403 /);
    expect(candidateRaw.headers["content-type"]).toBe(legacyRaw.headers["content-type"]);
    expect(candidateRaw.headers["content-security-policy"]).toBeDefined();
    expect(candidateRaw.body).toBe(legacyRaw.body);
  });

  it("enforces boot-hold 409 guard and cds_ ProxyOnly isolation against normal upstream", async () => {
    if (!tsServer || !tokenFile) {
      throw new Error("TS legacy server or token file was not initialized");
    }
    const guardDir = mkdtempSync(join(tmpdir(), "afdesk-rust-shadow-indep-"));
    const modeFile = join(guardDir, "host-mode");
    const shadowLog = join(guardDir, "shadow.jsonl");
    const resumeMarker = join(guardDir, "resume-ran");
    writeFileSync(modeFile, "boot-hold\n", "utf8");

    try {
      const rust = await spawnRustCandidate({
        version: CODEDEN_VERSION,
        legacyUpstream: tsServer.url,
        tokenFile,
        hostModeFile: modeFile,
        headlessHost: true,
        resumeCmd: `touch ${JSON.stringify(resumeMarker)}`,
        shadowLog,
        handles: rustHandles,
      });

      const blockedCases = loadBootHoldBlockedCases();
      expect(blockedCases.length).toBe(27);
      for (const blocked of blockedCases) {
        const res = await fetch(`${rust.url}${blocked.path}`, {
          method: "POST",
          headers: {
            authorization: `Bearer ${TOKEN}`,
            "content-type": "application/json",
          },
          body: "{}",
        });
        expect(res.status, `expected 409 for ${blocked.id} (${blocked.path})`).toBe(409);
        const body = (await res.json()) as { error: { code: string } };
        expect(body.error.code).toBe("host_boot_hold");
      }

      const cdsRes = await fetch(`${rust.url}/api/host/resume`, {
        method: "POST",
        headers: { authorization: "Bearer cds_unverified" },
      });
      expect(cdsRes.status).toBe(401);
      const cdsBody = (await cdsRes.json()) as { error: { code: string } };
      expect(cdsBody.error.code).toBe("unauthorized");
      expect(existsSync(resumeMarker)).toBe(false);

      expect(existsSync(shadowLog)).toBe(true);
      if (process.platform !== "win32") {
        expect(statSync(shadowLog).mode & 0o777).toBe(0o600);
      }
      const shadowText = readFileSync(shadowLog, "utf8");
      expect(shadowText).not.toContain(TOKEN);
      expect(shadowText).not.toContain("cds_unverified");
      for (const line of shadowText.trim().split(/\r?\n/)) {
        const entry = JSON.parse(line) as Record<string, unknown>;
        expect(entry).not.toHaveProperty("body");
      }
    } finally {
      rmSync(guardDir, { recursive: true, force: true });
    }
  });

  it("achieves 100% parity across boot-hold 14 patterns, resume 200 clean shutdown, 502 error parity, and standalone 500", async () => {
    if (!tokenFile) {
      throw new Error("Token file was not initialized");
    }
    expect(countCassetteCases(BOOTHOLD_CASSETTE_PATH)).toBe(30);
    const bootHoldDir = mkdtempSync(join(tmpdir(), "afdesk-rust-shadow-bh-"));
    const modeFile = join(bootHoldDir, "host-mode");
    writeFileSync(modeFile, "boot-hold\n", "utf8");

    let failingTs: RunningServer | undefined;
    let bootHoldTs: RunningServer | undefined;
    try {
      const failureDetail = "resume helper failed deterministically";
      failingTs = await startServer({
        port: 0,
        dataDir: join(bootHoldDir, "ts-fail"),
        token: TOKEN,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        afdeskFlags: { headlessHost: true },
        host: {
          modeFile,
          resumeHelper: async () => {
            throw new Error(failureDetail);
          },
        },
      });
      const failingRust = await spawnRustCandidate({
        version: CODEDEN_VERSION,
        legacyUpstream: failingTs.url,
        tokenFile,
        hostModeFile: modeFile,
        headlessHost: true,
        resumeCmd: `printf '%s' ${JSON.stringify(failureDetail)} >&2; exit 1`,
        handles: rustHandles,
      });

      const resume502Cassette = join(bootHoldDir, "resume-502-cassette.jsonl");
      writeFileSync(
        resume502Cassette,
        `${JSON.stringify({
          kind: "http",
          id: "boot-hold-host-resume-502",
          method: "POST",
          path: "/api/host/resume",
          headers: {},
          auth: "bearer",
          body: null,
          volatile: {},
        })}\n`,
        "utf8",
      );
      const resume502Diff = await runShadowVerifier({
        legacyUrl: failingTs.url,
        candidateUrl: failingRust.url,
        cassettePath: resume502Cassette,
        tokenFile,
      });
      expect(resume502Diff.exitCode).toBe(0);
      expect(resume502Diff.report.ok).toBe(true);
      expect(resume502Diff.report.total).toBe(1);
      expect(resume502Diff.report.matched).toBe(1);
      expect(resume502Diff.report.mismatched).toBe(0);

      const rust502 = await fetch(`${failingRust.url}/api/host/resume`, {
        method: "POST",
        headers: { authorization: `Bearer ${TOKEN}` },
      });
      expect(rust502.status).toBe(502);
      const rust502Body = (await rust502.json()) as {
        error: { code: string; message: string };
      };
      expect(rust502Body).toEqual({
        error: {
          code: "host_resume_failed",
          message: `Failed to invoke host resume helper: ${failureDetail}`,
        },
      });
      await failingRust.stop();
      await failingTs.close({ stopRunner: false });
      failingTs = undefined;

      const standaloneRust = await spawnRustCandidate({
        version: CODEDEN_VERSION,
        tokenFile,
        hostModeFile: modeFile,
        headlessHost: true,
        handles: rustHandles,
      });
      const rust500 = await fetch(`${standaloneRust.url}/api/host/resume`, {
        method: "POST",
        headers: { authorization: `Bearer ${TOKEN}` },
      });
      expect(rust500.status).toBe(500);
      const rust500Body = (await rust500.json()) as {
        error: { code: string; message: string };
      };
      expect(rust500Body).toEqual({
        error: {
          code: "host_resume_unavailable",
          message: "Host resume handler is not configured",
        },
      });
      await standaloneRust.stop();

      let resolveTsShutdown: (exitCode: number) => void = () => {};
      const tsShutdownCode = new Promise<number>((resolveShutdown) => {
        resolveTsShutdown = resolveShutdown;
      });
      bootHoldTs = await startServer({
        port: 0,
        dataDir: join(bootHoldDir, "ts-ok"),
        token: TOKEN,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        afdeskFlags: { headlessHost: true },
        host: { modeFile, resumeHelper: async () => {} },
        onShutdownRequest: (exitCode) => {
          resolveTsShutdown(exitCode);
        },
      });
      const rust = await spawnRustCandidate({
        version: CODEDEN_VERSION,
        legacyUpstream: bootHoldTs.url,
        tokenFile,
        hostModeFile: modeFile,
        headlessHost: true,
        resumeCmd: "true",
        handles: rustHandles,
      });

      const { exitCode, report } = await runShadowVerifier({
        legacyUrl: bootHoldTs.url,
        candidateUrl: rust.url,
        cassettePath: BOOTHOLD_CASSETTE_PATH,
        tokenFile,
      });

      expect(exitCode).toBe(0);
      expect(report.ok).toBe(true);
      expect(report.total).toBe(30);
      expect(report.matched).toBe(30);
      expect(report.mismatched).toBe(0);
      expect(report.mismatches).toEqual([]);

      await expect(tsShutdownCode).resolves.toBe(0);
      await expect(rust.waitForExit()).resolves.toEqual({ code: 0, signal: null });
    } finally {
      if (failingTs) {
        await failingTs.close({ stopRunner: false });
      }
      if (bootHoldTs) {
        await bootHoldTs.close({ stopRunner: false });
      }
      rmSync(bootHoldDir, { recursive: true, force: true });
    }
  });
});

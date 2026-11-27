import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import { startServer } from "../src/server";
import type { RunningServer } from "../src/server-types";
import {
  assertResume502ByteParity,
  assertShadowLogRedacted,
  assertSseStreamParity,
  BOOTHOLD_CASSETTE_PATH,
  buildNonAsciiOriginRequest,
  countCassetteCases,
  loadBootHoldBlockedCases,
  runShadowVerifier,
  sendRawRequest,
  WAVE0_CASSETTE_PATH,
  writeCassetteLines,
} from "./helpers/rust-api-shadow-harness";
import {
  assertQueryTokenMobilePairParity,
  assertStranglerHostResumeParity,
  buildRustWorkspace,
  createTokenFile,
  execFileAsync,
  type ServerProcessHandle,
  spawnRustCandidate,
  spawnTsBootHoldChild,
  TOKEN,
} from "./helpers/rust-api-shadow-process";

describe("Wave 0 Rust Strangler Fig shadow differential parity", () => {
  const processHandles: ServerProcessHandle[] = [];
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
    while (processHandles.length > 0) {
      const handle = processHandles.pop();
      if (handle) await handle.stop();
    }
  });

  afterAll(async () => {
    while (processHandles.length > 0) {
      const handle = processHandles.pop();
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
      handles: processHandles,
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
  }, 15_000);

  it("streams AG-UI SSE events incrementally with differential parity", async () => {
    if (!tsServer || !tokenFile) {
      throw new Error("TS legacy server or token file was not initialized");
    }
    const rust = await spawnRustCandidate({
      version: CODEDEN_VERSION,
      legacyUpstream: tsServer.url,
      tokenFile,
      handles: processHandles,
    });
    await assertSseStreamParity({ legacyUrl: tsServer.url, candidateUrl: rust.url });
  }, 15_000);

  it("detects a version mutant with non-zero exit, exact mismatched=1, and SHA-256 fingerprint", async () => {
    if (!tsServer || !tokenFile) {
      throw new Error("TS legacy server or token file was not initialized");
    }
    const mutant = await spawnRustCandidate({
      version: "0.0.0-mutant",
      legacyUpstream: tsServer.url,
      tokenFile,
      handles: processHandles,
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
  }, 15_000);

  it("matches body limits (413 vs POST /api/sessions) and rejects non-ASCII Origin", async () => {
    if (!tsServer || !tokenFile || !dataDir) {
      throw new Error("TS legacy server or temp workspace was not initialized");
    }
    const rust = await spawnRustCandidate({
      version: CODEDEN_VERSION,
      legacyUpstream: tsServer.url,
      tokenFile,
      handles: processHandles,
    });

    const overOneMib = "x".repeat(1024 * 1024 + 1);
    const bodyLimitCassette = writeCassetteLines(join(dataDir, "body-limit-cassette.jsonl"), [
      {
        kind: "http",
        id: "body-limit-normal-413",
        method: "POST",
        path: "/api/host/resume",
        headers: {},
        auth: "bearer",
        body: JSON.stringify({ pad: overOneMib }),
        volatile: {},
      },
      {
        kind: "http",
        id: "body-limit-sessions-over-1mib",
        method: "POST",
        path: "/api/sessions",
        headers: {},
        auth: "bearer",
        body: JSON.stringify({ projectId: "missing", prompt: overOneMib }),
        volatile: {},
      },
    ]);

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

    const legacyRaw = await sendRawRequest(
      tsServer.port,
      buildNonAsciiOriginRequest(tsServer.port),
    );
    const candidateRaw = await sendRawRequest(rust.port, buildNonAsciiOriginRequest(rust.port));
    expect(legacyRaw.statusLine).toMatch(/^HTTP\/1\.1 403 /);
    expect(candidateRaw.statusLine).toMatch(/^HTTP\/1\.1 403 /);
    expect(candidateRaw.headers["content-type"]).toBe(legacyRaw.headers["content-type"]);
    expect(candidateRaw.headers["content-security-policy"]).toBeDefined();
    expect(candidateRaw.body).toBe(legacyRaw.body);
  }, 15_000);

  it("enforces boot-hold 409 guard and cds_ ProxyOnly isolation against normal upstream", async () => {
    if (!tsServer || !tokenFile) {
      throw new Error("TS legacy server or token file was not initialized");
    }
    const guardDir = mkdtempSync(join(tmpdir(), "afdesk-rust-shadow-indep-"));
    const modeFile = join(guardDir, "host-mode");
    const shadowLog = join(guardDir, "shadow.jsonl");
    writeFileSync(modeFile, "boot-hold\n", "utf8");

    try {
      const rust = await spawnRustCandidate({
        version: CODEDEN_VERSION,
        legacyUpstream: tsServer.url,
        tokenFile,
        hostModeFile: modeFile,
        headlessHost: true,
        shadowLog,
        handles: processHandles,
      });

      const blockedCases = loadBootHoldBlockedCases();
      expect(blockedCases.length).toBe(27);
      for (const blocked of blockedCases) {
        const res = await fetch(`${rust.url}${blocked.path}`, {
          method: "POST",
          headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" },
          body: "{}",
        });
        expect(res.status, `expected 409 for ${blocked.id} (${blocked.path})`).toBe(409);
        const body = (await res.json()) as { error: { code: string } };
        expect(body.error.code).toBe("host_boot_hold");
      }
      const cdsRes = await fetch(`${rust.url}/api/sessions`, {
        method: "POST",
        headers: { authorization: "Bearer cds_unverified", "content-type": "application/json" },
        body: "{}",
      });
      expect(cdsRes.status).toBe(401);
      const cdsBody = (await cdsRes.json()) as { error: { code: string } };
      expect(cdsBody.error.code).toBe("unauthorized");
      const normalResumeRes = await fetch(`${rust.url}/api/host/resume`, {
        method: "POST",
        headers: { authorization: `Bearer ${TOKEN}` },
      });
      expect(normalResumeRes.status).toBe(409);
      const normalResumeBody = (await normalResumeRes.json()) as { error: { code: string } };
      expect(normalResumeBody.error.code).toBe("host_resume_forbidden");
      await assertQueryTokenMobilePairParity(tsServer.url, rust.url);
      const secretQueryRes = await fetch(
        `${rust.url}/api/host/status?redirect=https://example.test/cb?token=NESTED_SECRET&token[]=BRACKET_SECRET`,
        { headers: { authorization: `Bearer ${TOKEN}` } },
      );
      expect(secretQueryRes.status).toBe(200);
      assertShadowLogRedacted(
        shadowLog,
        [TOKEN, "cds_unverified", "NESTED_SECRET", "BRACKET_SECRET"],
        ["/api/host/status?"],
      );
    } finally {
      rmSync(guardDir, { recursive: true, force: true });
    }
  }, 15_000);

  it("achieves 100% parity across boot-hold 14 patterns, resume 200 OS exit-0, 502 error parity, and standalone 500", async () => {
    if (!tokenFile) {
      throw new Error("Token file was not initialized");
    }
    expect(countCassetteCases(BOOTHOLD_CASSETTE_PATH)).toBe(30);
    const bootHoldDir = mkdtempSync(join(tmpdir(), "afdesk-rust-shadow-bh-"));
    const modeFile = join(bootHoldDir, "host-mode");
    writeFileSync(modeFile, "boot-hold\n", "utf8");

    let failingTs: RunningServer | undefined;
    try {
      if (process.platform !== "win32") {
        const resume502Cassette = writeCassetteLines(join(bootHoldDir, "resume-502.jsonl"), [
          {
            kind: "http",
            id: "boot-hold-host-resume-502",
            method: "POST",
            path: "/api/host/resume",
            headers: {},
            auth: "bearer",
            body: null,
            volatile: {},
          },
        ]);
        for (const [idx, scenario] of [
          {
            cmd: "echo 'hostctl resume boom' >&2; exit 7",
            expectedMessage:
              "Failed to invoke host resume helper: Command failed: /bin/sh -c echo 'hostctl resume boom' >&2; exit 7\nhostctl resume boom\n",
          },
          {
            cmd: "exit 7",
            expectedMessage:
              "Failed to invoke host resume helper: Command failed: /bin/sh -c exit 7\n",
          },
        ].entries()) {
          failingTs = await startServer({
            port: 0,
            dataDir: join(bootHoldDir, `ts-fail-${idx}`),
            token: TOKEN,
            runner: false,
            secrets: "memory",
            checkSetupOnStart: false,
            afdeskFlags: { headlessHost: true },
            host: {
              modeFile,
              resumeHelper: async () => {
                await execFileAsync("/bin/sh", ["-c", scenario.cmd], { encoding: "utf8" });
              },
            },
          });
          const failingRust = await spawnRustCandidate({
            version: CODEDEN_VERSION,
            tokenFile,
            hostModeFile: modeFile,
            headlessHost: true,
            resumeCmd: scenario.cmd,
            handles: processHandles,
          });
          await assertResume502ByteParity({
            legacyUrl: failingTs.url,
            candidateUrl: failingRust.url,
            cassettePath: resume502Cassette,
            tokenFile,
            expectedMessage: scenario.expectedMessage,
          });
          await failingRust.stop();
          await failingTs.close({ stopRunner: false });
          failingTs = undefined;
        }
      }
      const standaloneRust = await spawnRustCandidate({
        version: CODEDEN_VERSION,
        tokenFile,
        hostModeFile: modeFile,
        headlessHost: true,
        handles: processHandles,
      });
      const rust500 = await fetch(`${standaloneRust.url}/api/host/resume`, {
        method: "POST",
        headers: { authorization: `Bearer ${TOKEN}` },
      });
      expect(rust500.status).toBe(500);
      expect(await rust500.json()).toEqual({
        error: {
          code: "host_resume_unavailable",
          message: "Host resume handler is not configured",
        },
      });
      await standaloneRust.stop();
      if (process.platform !== "win32") {
        const tsBootHoldChild = await spawnTsBootHoldChild({
          dataDir: join(bootHoldDir, "ts-ok"),
          tokenFile,
          modeFile,
          handles: processHandles,
        });
        const rust = await spawnRustCandidate({
          version: CODEDEN_VERSION,
          tokenFile,
          hostModeFile: modeFile,
          headlessHost: true,
          resumeCmd: "true",
          handles: processHandles,
        });
        const { exitCode, report } = await runShadowVerifier({
          legacyUrl: tsBootHoldChild.url,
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
        await expect(tsBootHoldChild.waitForExit()).resolves.toEqual({ code: 0, signal: null });
        await expect(rust.waitForExit()).resolves.toEqual({ code: 0, signal: null });
      }
      await assertStranglerHostResumeParity({
        bootHoldDir,
        tokenFile,
        modeFile,
        version: CODEDEN_VERSION,
        handles: processHandles,
      });
    } finally {
      if (failingTs) {
        await failingTs.close({ stopRunner: false });
      }
      rmSync(bootHoldDir, { recursive: true, force: true });
    }
  }, 30_000);
});

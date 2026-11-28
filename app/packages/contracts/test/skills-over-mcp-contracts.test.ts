import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  computeQaOverallVerdict,
  GetQaRequestInputSchema,
  ProviderCapabilities,
  type QaAttempt,
  type QaRequestSummary,
  QaRequestSummarySchema,
  RunnerCommand,
  type SkillInventoryRecord,
  SkillInventoryRecordSchema,
  type SkillLock,
  SkillLockSchema,
  selectLatestQaAttemptsByPlatform,
} from "../src";

const SHA256_A = "a".repeat(64);
const SHA256_B = "b".repeat(64);
const COMMIT_40 = "4c74f1885b21c5440cfb7eb2562b8dd2f66a9cf0";
const contractsSrcDir = resolve(fileURLToPath(new URL("../src", import.meta.url)));

const roundTrip = <T>(schema: { parse: (v: unknown) => T }, value: T) =>
  expect(schema.parse(JSON.parse(JSON.stringify(value)))).toEqual(value);

const sampleSummary: QaRequestSummary = {
  requestId: "req-1",
  commitSha: COMMIT_40,
  suiteId: "smoke-p0",
  suiteVersion: "v1",
  requiredPlatforms: ["android", "ios"],
  requestState: "approved",
  executionApproved: true,
  platforms: [
    {
      platform: "android",
      attempt: 1,
      state: "reported",
      verdict: "PASS",
      integrity: "ok",
      code: null,
      hasFailedStep: false,
      tests: {
        total: 2,
        pass: 2,
        fail: 0,
        blocked: 0,
        unknown: 0,
        failedRequiredIds: [],
        omittedFailedCount: 0,
      },
      evidence: {
        resultSha256: SHA256_A,
        builtCommitSha: COMMIT_40,
      },
    },
    {
      platform: "ios",
      attempt: null,
      state: "none",
      verdict: null,
      integrity: "ok",
      code: null,
      hasFailedStep: false,
      tests: {
        total: 0,
        pass: 0,
        fail: 0,
        blocked: 0,
        unknown: 0,
        failedRequiredIds: [],
        omittedFailedCount: 0,
      },
      evidence: {
        resultSha256: null,
        builtCommitSha: null,
      },
    },
  ],
  overall: {
    verdict: "queued",
    undeterminedPlatforms: ["ios"],
  },
  isAfRunDone: false,
};

const sampleLock: SkillLock = {
  schema: 1,
  skills: [
    {
      id: "qa-summary",
      tier: "desk",
      releases: [
        {
          version: "1.0.0",
          source: {
            path: "skills/desk/qa-summary/1.0.0",
            baseCommit: COMMIT_40,
          },
          files: [
            {
              relPath: "SKILL.md",
              sha256: SHA256_A,
              bytes: 1234,
            },
          ],
          tree: {
            algo: "desk-tree-v1",
            sha256: SHA256_B,
          },
          body: {
            algo: "desk-body-v1",
            sha256: SHA256_A,
            bytes: 1000,
          },
          toolPolicy: ["get_qa_request"],
          license: "MIT",
          provenance: {
            origin: "agentflow-desk",
            upstream: null,
          },
          revoked: false,
        },
      ],
    },
  ],
};

describe("Skills over MCP (#167) Stage 1 contracts", () => {
  it("keeps qa-summary.ts and skill-bundle.ts browser-safe with zero node:* imports or Buffer", () => {
    for (const file of ["qa-summary.ts", "skill-bundle.ts"]) {
      const source = readFileSync(resolve(contractsSrcDir, file), "utf8");
      expect(source, file).not.toMatch(/from\s+["']node:/);
      expect(source, file).not.toMatch(/\bBuffer\b/);
    }
  });

  it("round-trips GetQaRequestInputSchema, QaRequestSummarySchema, SkillLockSchema, and SkillInventoryRecordSchema", () => {
    roundTrip(GetQaRequestInputSchema, { requestId: "req-1" });
    roundTrip(QaRequestSummarySchema, sampleSummary);
    roundTrip(SkillLockSchema, sampleLock);

    const inventoryRecord: SkillInventoryRecord = {
      tier: "desk-release",
      id: "qa-summary",
      botId: null,
      version: "1.0.0",
      digest: {
        algo: "desk-tree-v1",
        value: SHA256_B,
      },
      source: "skills/desk/qa-summary/1.0.0",
      pinnedAt: null,
      legacy: false,
    };
    roundTrip(SkillInventoryRecordSchema, inventoryRecord);
  });

  it("strictly rejects extra keys on GetQaRequestInputSchema and QaRequestSummarySchema", () => {
    expect(
      GetQaRequestInputSchema.safeParse({ requestId: "req-1", projectId: "proj-1" }).success,
    ).toBe(false);
    expect(
      QaRequestSummarySchema.safeParse({ ...sampleSummary, projectId: "proj-1" }).success,
    ).toBe(false);
    expect(QaRequestSummarySchema.safeParse({ ...sampleSummary, isAfRunDone: true }).success).toBe(
      false,
    );
    expect(
      QaRequestSummarySchema.safeParse({
        ...sampleSummary,
        overall: { verdict: "integrity_error", undeterminedPlatforms: ["ios"] },
      }).success,
    ).toBe(true);
  });

  it("strictly rejects protocol and client keys on SkillLockSchema", () => {
    expect(SkillLockSchema.safeParse({ ...sampleLock, export: {} }).success).toBe(false);
    expect(SkillLockSchema.safeParse({ ...sampleLock, sep2640: true }).success).toBe(false);
    expect(SkillLockSchema.safeParse({ ...sampleLock, materialize: {} }).success).toBe(false);

    const baseSkill = sampleLock.skills[0];
    const baseRelease = baseSkill?.releases[0];
    if (!baseSkill || !baseRelease) throw new Error("Missing sample release");

    for (const forbiddenKey of ["export", "sep2640", "materialize", "claude", "codex", "agy"]) {
      expect(
        SkillLockSchema.safeParse({
          schema: 1,
          skills: [{ ...baseSkill, [forbiddenKey]: true }],
        }).success,
        `skill.${forbiddenKey}`,
      ).toBe(false);
      expect(
        SkillLockSchema.safeParse({
          schema: 1,
          skills: [
            {
              ...baseSkill,
              releases: [{ ...baseRelease, [forbiddenKey]: {} }],
            },
          ],
        }).success,
        `release.${forbiddenKey}`,
      ).toBe(false);
    }
  });

  it("supports ProviderCapabilities.textOnlyOneShot and provider.oneShot toolMode", () => {
    const caps = ProviderCapabilities.parse({
      resume: true,
      steer: false,
      interrupt: true,
      approvals: true,
      userQuestions: false,
      subagents: false,
      rollback: false,
      fork: false,
      images: false,
      planMode: false,
      reasoningEffort: false,
      mcp: true,
      skills: false,
      oneShot: true,
      textOnlyOneShot: true,
    });
    expect(caps.textOnlyOneShot).toBe(true);

    const cmd = RunnerCommand.parse({
      name: "provider.oneShot",
      providerId: "claude",
      prompt: "Summarize QA",
      toolMode: "none",
    });
    expect(cmd.name).toBe("provider.oneShot");
    if (cmd.name === "provider.oneShot") {
      expect(cmd.toolMode).toBe("none");
    }

    expect(
      RunnerCommand.safeParse({
        name: "provider.oneShot",
        providerId: "claude",
        prompt: "Summarize QA",
        toolMode: "all",
      }).success,
    ).toBe(false);
  });

  it("selects latest attempt per platform and rejects contradicted cancelled+PASS verdict (V7)", () => {
    const baseResult = {
      status: "PASS" as const,
      code: null,
      builtCommitSha: COMMIT_40,
      requiredTestIds: ["smoke.launch"],
      tests: [{ id: "smoke.launch", status: "PASS" as const }],
      resultSha256: SHA256_A,
      isAfRunDone: false as const,
    };

    const attempts: Pick<QaAttempt, "platform" | "attempt" | "state" | "result">[] = [
      { platform: "android", attempt: 1, state: "reported", result: baseResult },
      { platform: "ios", attempt: 1, state: "reported", result: { ...baseResult, status: "FAIL" } },
      { platform: "ios", attempt: 2, state: "cancelled", result: baseResult },
    ];

    const latest = selectLatestQaAttemptsByPlatform(attempts);
    expect(latest.get("android")?.attempt).toBe(1);
    expect(latest.get("ios")?.attempt).toBe(2);

    expect(computeQaOverallVerdict(["android", "ios"], attempts)).toBe("queued");
    expect(computeQaOverallVerdict(["android", "ios"], attempts)).not.toBe("PASS");
  });
});

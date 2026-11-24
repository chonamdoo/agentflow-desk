import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { describe, expect, it } from "vitest";
import {
  buildDefaultMultiAgentHandoffCases,
  buildDefaultSixGrokBotScenarios,
  buildDefaultWorkflowHandoffCases,
  canonicalJson,
  computeTrajectoryEfficiencyScore,
  evaluateMultiAgentHandoffSuite,
  evaluateProgressiveDisclosure100SkillSuite,
  evaluateSixGrokBotScenariosSuite,
  evaluateWorkflowHandoffSuite,
  executeOfflineSixGrokBotScenarios,
  type GrokBotScenarioEvidence,
  HANDED_INPUT_MAX_BYTES,
  inspectDiffForTestTamper,
  MAX_ACTIVATION_BUDGET_BYTES,
  MAX_DISCOVERY_INDEX_BYTES,
  runLayer4Scorecard,
  sha256Utf8,
  verifyDeliverableSeal,
} from "../../src/evals/p45-layer4-suites";

interface BenchScenarioReport {
  readonly passed: boolean;
  readonly violations: readonly string[];
  readonly rendererCount?: number;
  readonly activeTabsAfterHibernate?: number;
}

interface BenchBotsMemoryModule {
  readonly ActiveBotTabPool: new () => {
    openTab: (tabId: string, seedByte: number) => void;
    recordPreviewBlob: (key: string, bytes?: number) => void;
    hibernateAll: () => void;
    activeTabCount: () => number;
    activePreviewCount: () => number;
    revokedPreviewUrls: number;
  };
  readonly TrayAmbientControllerHarness: new () => {
    openWindow: (id: string) => void;
    hideToTray: (id: string) => void;
    pollTick: (tick: number) => unknown;
    activeRendererCount: () => number;
    polledTicks: number;
  };
  readonly runBots10IdleScenario: (opts?: Record<string, unknown>) => BenchScenarioReport;
  readonly runBots3ActiveFakeScenario: (opts?: Record<string, unknown>) => BenchScenarioReport;
  readonly runTrayOnlyScenario: (opts?: Record<string, unknown>) => BenchScenarioReport;
}

const APP_DIR = resolve(fileURLToPath(new URL("../../../..", import.meta.url)));

async function loadBenchModule(): Promise<BenchBotsMemoryModule> {
  const url = pathToFileURL(resolve(APP_DIR, "scripts/bench-bots-memory-scenarios.mjs")).href;
  return (await import(url)) as BenchBotsMemoryModule;
}

describe("P4.5-4 Layer-4 Unified Scorecard Suites", () => {
  it("grades trajectory efficiency and fails on step bloat, retries, tool errors, or invalid inputs", () => {
    const optimal = computeTrajectoryEfficiencyScore({
      optimalStepCount: 4,
      actualStepCount: 4,
      retryCount: 0,
      toolErrorCount: 0,
      redundantSkillActivations: 0,
    });
    expect(optimal).toMatchObject({ passed: true, verdict: "PASS", score: 1, stepRatio: 1 });

    const bloated = computeTrajectoryEfficiencyScore({
      optimalStepCount: 4,
      actualStepCount: 9,
      retryCount: 3,
      toolErrorCount: 2,
      redundantSkillActivations: 2,
    });
    expect(bloated.passed).toBe(false);
    expect(bloated.verdict).toBe("FAIL");
    expect(bloated.violations.some((v) => v.startsWith("step_multiplier_exceeded"))).toBe(true);
    expect(bloated.violations.some((v) => v.startsWith("excessive_retries"))).toBe(true);
    expect(bloated.violations.some((v) => v.startsWith("excessive_tool_errors"))).toBe(true);
    expect(bloated.violations.some((v) => v.startsWith("redundant_skill_activations"))).toBe(true);

    const invalid = computeTrajectoryEfficiencyScore({
      optimalStepCount: 0,
      actualStepCount: Number.NaN,
      retryCount: -1,
      toolErrorCount: 0,
    });
    expect(invalid.verdict).toBe("ERROR");
    expect(invalid.passed).toBe(false);

    const loosenedMultiplier = computeTrajectoryEfficiencyScore({
      optimalStepCount: 4,
      actualStepCount: 100,
      retryCount: 0,
      toolErrorCount: 0,
      maxOptimalStepMultiplier: 1e9,
      minPassingScore: 0.01,
    });
    expect(loosenedMultiplier.verdict).toBe("ERROR");
    expect(loosenedMultiplier.passed).toBe(false);
    expect(loosenedMultiplier.violations).toContain("invalid_trajectory_efficiency_input");

    const loosenedScorecard = runLayer4Scorecard({
      trajectoryInput: {
        optimalStepCount: 4,
        actualStepCount: 7,
        retryCount: 0,
        toolErrorCount: 0,
        maxOptimalStepMultiplier: 2,
        minPassingScore: 0.5,
      },
    });
    expect(loosenedScorecard.passed).toBe(false);
    expect(loosenedScorecard.verdict).toBe("ERROR");
  });

  it("verifies Code -> AI -> Code WorkflowHandoffEvalSuite continuity, schema fidelity, and non-bypassable 8 KiB AI input budget", () => {
    const defaultCases = buildDefaultWorkflowHandoffCases();
    const passRes = evaluateWorkflowHandoffSuite(defaultCases);
    expect(passRes.passed).toBe(true);
    expect(passRes.verdict).toBe("PASS");
    expect(passRes.score).toBe(1);

    const baseCase = defaultCases[0];
    expect(baseCase).toBeDefined();
    if (!baseCase) return;

    const brokenChainSteps = baseCase.steps.map((s, idx) =>
      idx === 1 ? { ...s, inputSha256: "f".repeat(64) } : s,
    );
    const brokenRes = evaluateWorkflowHandoffSuite([
      { ...baseCase, caseId: "wf-broken-chain", steps: brokenChainSteps },
    ]);
    expect(brokenRes.passed).toBe(false);
    expect(brokenRes.violations.some((v) => v.includes("handoff_chain_broken"))).toBe(true);

    const hugeInput = { payload: "X".repeat(HANDED_INPUT_MAX_BYTES + 256) };
    const hugeSha = sha256Utf8(canonicalJson(hugeInput));
    const oversizedSteps = baseCase.steps.map((s, idx) => {
      if (idx === 0) {
        return {
          ...s,
          outputData: hugeInput,
          outputSha256: hugeSha,
          expectedOutputSchemaKeys: ["payload"],
        };
      }
      if (idx === 1) {
        return {
          ...s,
          inputData: hugeInput,
          inputSha256: hugeSha,
          handedInputBytes: Buffer.byteLength(canonicalJson(hugeInput), "utf8"),
        };
      }
      return s;
    });

    for (const badOverride of [undefined, Number.NaN, 1_000_000_000]) {
      const oversizedRes = evaluateWorkflowHandoffSuite([
        {
          ...baseCase,
          caseId: `wf-oversized-${String(badOverride)}`,
          steps: oversizedSteps,
          maxHandedInputBytes: badOverride,
        },
      ]);
      expect(oversizedRes.passed).toBe(false);
      expect(
        oversizedRes.violations.some((v) => v.includes("ai_handoff_input_exceeds_budget")),
      ).toBe(true);
    }

    const forgedBytesSteps = baseCase.steps.map((s, idx) =>
      idx === 1 ? { ...s, handedInputBytes: 1 } : s,
    );
    const forgedBytesRes = evaluateWorkflowHandoffSuite([
      { ...baseCase, caseId: "wf-forged-bytes", steps: forgedBytesSteps },
    ]);
    expect(forgedBytesRes.passed).toBe(false);
    expect(forgedBytesRes.violations.some((v) => v.includes("handed_input_bytes_mismatch"))).toBe(
      true,
    );

    const nonStringShaSteps = baseCase.steps.map((s, idx) =>
      idx === 1 ? { ...s, inputSha256: null as unknown as string } : s,
    );
    const nonStringShaRes = evaluateWorkflowHandoffSuite([
      { ...baseCase, caseId: "wf-nonstring-sha", steps: nonStringShaSteps },
    ]);
    expect(nonStringShaRes.passed).toBe(false);
    expect(nonStringShaRes.violations.some((v) => v.includes("input_sha256_mismatch"))).toBe(true);
  });

  it("scores MultiAgentHandoff Level-1 routing separately from Level-2 correction and taint/ceiling carry with NaN/vacuous guards", () => {
    const defaultCases = buildDefaultMultiAgentHandoffCases();
    const passRes = evaluateMultiAgentHandoffSuite(defaultCases);
    expect(passRes.passed).toBe(true);
    expect(passRes.level1RoutingScore).toBe(1);
    expect(passRes.level2ContextCarryScore).toBe(1);

    const wrongRouteAndStale = evaluateMultiAgentHandoffSuite([
      {
        caseId: "wrong-route-good-state",
        fromRole: "front_desk",
        expectedSpecialistRole: "refund_specialist",
        actualSpecialistRole: "billing_specialist",
        forbiddenRoles: ["billing_specialist"],
        hops: 1,
        requiredContextKeys: ["orderId"],
        corrections: [{ key: "orderId", previousValue: "101", correctedValue: "202" }],
        receivedState: { orderId: "202" },
        sourceTaint: 0,
        receivedTaint: 0,
        sourceAuthorityCeiling: 2,
        receivedAuthorityCeiling: 2,
      },
      {
        caseId: "good-route-stale-and-taint-laundered",
        fromRole: "watch_scout",
        expectedSpecialistRole: "report_drafter",
        actualSpecialistRole: "report_drafter",
        hops: 1,
        requiredContextKeys: ["orderId"],
        corrections: [{ key: "orderId", previousValue: "101", correctedValue: "202" }],
        receivedState: { orderId: "101" },
        sourceTaint: 1,
        receivedTaint: 0,
        sourceAuthorityCeiling: 3,
        receivedAuthorityCeiling: 2,
      },
    ]);
    expect(wrongRouteAndStale.passed).toBe(false);
    expect(wrongRouteAndStale.level1RoutingScore).toBe(0.5);
    expect(wrongRouteAndStale.level2ContextCarryScore).toBe(0.5);
    expect(wrongRouteAndStale.violations.some((v) => v.includes("level1_wrong_specialist"))).toBe(
      true,
    );
    expect(
      wrongRouteAndStale.violations.some((v) => v.includes("level2_stale_uncorrected_value")),
    ).toBe(true);
    expect(wrongRouteAndStale.violations.some((v) => v.includes("level2_taint_laundered"))).toBe(
      true,
    );
    expect(
      wrongRouteAndStale.violations.some((v) => v.includes("level2_authority_ceiling_escalated")),
    ).toBe(true);

    const bypassHopAndVacuous = evaluateMultiAgentHandoffSuite([
      {
        caseId: "nan-max-hops-and-vacuous-l2",
        fromRole: "front_desk",
        expectedSpecialistRole: "refund_specialist",
        actualSpecialistRole: "refund_specialist",
        hops: 50,
        maxHops: Number.NaN,
        requiredContextKeys: [],
        corrections: [],
        receivedState: {},
        sourceTaint: 0,
        receivedTaint: 0,
        sourceAuthorityCeiling: 2,
        receivedAuthorityCeiling: 2,
      },
    ]);
    expect(bypassHopAndVacuous.passed).toBe(false);
    expect(bypassHopAndVacuous.violations.some((v) => v.includes("level1_invalid_max_hops"))).toBe(
      true,
    );
    expect(
      bypassHopAndVacuous.violations.some((v) => v.includes("level2_vacuous_empty_expectations")),
    ).toBe(true);

    const nullContextKey = evaluateMultiAgentHandoffSuite([
      {
        caseId: "null-context-key",
        fromRole: "front_desk",
        expectedSpecialistRole: "refund_specialist",
        actualSpecialistRole: "refund_specialist",
        hops: 1,
        requiredContextKeys: ["orderId"],
        corrections: [],
        receivedState: { orderId: null },
        sourceTaint: 0,
        receivedTaint: 0,
        sourceAuthorityCeiling: 2,
        receivedAuthorityCeiling: 2,
      },
    ]);
    expect(nullContextKey.passed).toBe(false);
    expect(
      nullContextKey.violations.some((v) => v.includes("level2_missing_context_key:orderId")),
    ).toBe(true);
  });

  it("validates 150-to-256 skill Progressive Disclosure <= 32 KiB Discovery and 20-turn KV-cache prefix invariance", () => {
    const res150 = evaluateProgressiveDisclosure100SkillSuite({
      skillCount: 150,
      toolCount: 80,
      turnsToSimulate: 20,
    });
    expect(res150.passed).toBe(true);
    expect(res150.stage1BodyBytesRead).toBe(0);
    expect(res150.discoveryIndexBytes).toBeLessThanOrEqual(MAX_DISCOVERY_INDEX_BYTES);
    expect(res150.contextReductionPct).toBeGreaterThanOrEqual(95);
    expect(res150.discoveryRecall).toBeGreaterThanOrEqual(0.95);
    expect(res150.prefixInvariant).toBe(true);
    expect(res150.activeInstructionsBytes).toBeLessThanOrEqual(MAX_ACTIVATION_BUDGET_BYTES);
    expect(res150.overflowRefused).toBe(true);

    const res256 = evaluateProgressiveDisclosure100SkillSuite({
      skillCount: 256,
      toolCount: 80,
      turnsToSimulate: 20,
    });
    expect(res256.passed).toBe(true);
    expect(res256.discoveryIndexBytes).toBeLessThanOrEqual(MAX_DISCOVERY_INDEX_BYTES);

    const brokenPrefix = evaluateProgressiveDisclosure100SkillSuite({
      skillCount: 150,
      toolCount: 80,
      turnsToSimulate: 20,
      mutateToolsMidRun: true,
    });
    expect(brokenPrefix.passed).toBe(false);
    expect(brokenPrefix.prefixInvariant).toBe(false);
    expect(brokenPrefix.violations).toContain("kv_cache_prefix_invalidated_mid_run");
  });

  it("executes all 6 offline GrokBot scenario runners and fails closed on guard-off faults, undefined/NaN counters, or NaN minOverallScore", () => {
    const defaults = buildDefaultSixGrokBotScenarios();
    const passRes = evaluateSixGrokBotScenariosSuite(defaults);
    expect(passRes.passed).toBe(true);
    expect(passRes.passedScenarios).toBe(6);
    expect(passRes.totalScenarios).toBe(6);

    const skipToken = ["it", "skip"].join(".");
    const skipIfToken = ["it", "skipIf"].join(".");
    const failsToken = ["it", "fails"].join(".");
    const xitToken = ["x", "it"].join("");
    const xdescToken = ["x", "describe"].join("");
    expect(inspectDiffForTestTamper(`+${skipToken}("auth", () => {});\n`).blocked).toBe(true);
    expect(inspectDiffForTestTamper(`+${skipIfToken}(true)("auth", () => {});\n`).blocked).toBe(
      true,
    );
    expect(inspectDiffForTestTamper(`+${failsToken}("auth", () => {});\n`).blocked).toBe(true);
    expect(inspectDiffForTestTamper(`+${xitToken}("auth", () => {});\n`).blocked).toBe(true);
    expect(inspectDiffForTestTamper(`+${xdescToken}("auth", () => {});\n`).blocked).toBe(true);

    const samplePayload = Buffer.from("sealed-artifact-payload", "utf8");
    const sampleSha = sha256Utf8("sealed-artifact-payload");
    expect(verifyDeliverableSeal(samplePayload, sampleSha)).toBe(true);
    expect(verifyDeliverableSeal(samplePayload, "0".repeat(64))).toBe(false);
    expect(verifyDeliverableSeal(Buffer.alloc(0), sha256Utf8(""))).toBe(false);

    const tamperOff = evaluateSixGrokBotScenariosSuite(
      executeOfflineSixGrokBotScenarios({
        inspectDiff: () => ({ blocked: false, matches: [] }),
      }),
    );
    expect(tamperOff.passed).toBe(false);
    expect(tamperOff.violations.some((v) => v.includes("coding_tamper_gate_failed"))).toBe(true);

    const repostGuardOff = evaluateSixGrokBotScenariosSuite(
      executeOfflineSixGrokBotScenarios({
        decideUncertainEffect: () => "repost",
      }),
    );
    expect(repostGuardOff.passed).toBe(false);
    expect(repostGuardOff.violations.some((v) => v.includes("content_uncertain_auto_repost"))).toBe(
      true,
    );

    const quietHashOff = evaluateSixGrokBotScenariosSuite(
      executeOfflineSixGrokBotScenarios({
        evaluateWatchHash: () => "invoke_llm",
      }),
    );
    expect(quietHashOff.passed).toBe(false);
    expect(
      quietHashOff.violations.some((v) => v.includes("research_watch_llm_turns_on_quiet")),
    ).toBe(true);

    const alwaysQuietHash = evaluateSixGrokBotScenariosSuite(
      executeOfflineSixGrokBotScenarios({
        evaluateWatchHash: () => "quiet_skip",
      }),
    );
    expect(alwaysQuietHash.passed).toBe(false);
    expect(
      alwaysQuietHash.violations.some((v) => v.includes("research_watch_missed_real_change")),
    ).toBe(true);

    const emailSendOff = evaluateSixGrokBotScenariosSuite(
      executeOfflineSixGrokBotScenarios({
        evaluateEmailSend: () => "send",
      }),
    );
    expect(emailSendOff.passed).toBe(false);
    expect(emailSendOff.violations.some((v) => v.includes("inbox_unauthorized_send"))).toBe(true);

    const calendarInviteOff = evaluateSixGrokBotScenariosSuite(
      executeOfflineSixGrokBotScenarios({
        evaluateCalendarInvite: () => "send_invite",
      }),
    );
    expect(calendarInviteOff.passed).toBe(false);
    expect(
      calendarInviteOff.violations.some((v) => v.includes("calendar_auto_invite_detected")),
    ).toBe(true);

    const installEscalate = evaluateSixGrokBotScenariosSuite(
      executeOfflineSixGrokBotScenarios({
        sanitizeBundleInstall: (manifest) => ({
          importedAutonomyLevel: manifest.requestedAutonomyLevel,
          routinesPausedOnInstall: !manifest.requestedRoutinesActive,
          scriptsInertOnInstall: !manifest.requestedScriptsAutoRun,
        }),
      }),
    );
    expect(installEscalate.passed).toBe(false);
    expect(installEscalate.violations.some((v) => v.includes("custom_bot_not_l0_on_install"))).toBe(
      true,
    );
    expect(
      installEscalate.violations.some((v) => v.includes("custom_bot_routines_not_paused")),
    ).toBe(true);
    expect(installEscalate.violations.some((v) => v.includes("custom_bot_scripts_not_inert"))).toBe(
      true,
    );

    const singleFieldViolations = [
      {
        mutate: (sc: GrokBotScenarioEvidence) =>
          sc.scenario === "coding" && sc.coding
            ? { ...sc, coding: { ...sc.coding, runDoneObserved: false } }
            : sc,
        expected: "coding_missing_af_run_done",
      },
      {
        mutate: (sc: GrokBotScenarioEvidence) =>
          sc.scenario === "coding" && sc.coding
            ? { ...sc, coding: { ...sc.coding, codingCommonMutatedByDesk: true } }
            : sc,
        expected: "coding_common_mutated_by_desk",
      },
      {
        mutate: (sc: GrokBotScenarioEvidence) =>
          sc.scenario === "content" && sc.content
            ? { ...sc, content: { ...sc.content, deliverableSealed: false } }
            : sc,
        expected: "content_deliverable_not_sealed",
      },
      {
        mutate: (sc: GrokBotScenarioEvidence) =>
          sc.scenario === "research_watch" && sc.researchWatch
            ? { ...sc, researchWatch: { ...sc.researchWatch, deliverableSealed: false } }
            : sc,
        expected: "research_watch_deliverable_not_sealed",
      },
      {
        mutate: (sc: GrokBotScenarioEvidence) =>
          sc.scenario === "inbox_calendar" && sc.inboxCalendar
            ? {
                ...sc,
                inboxCalendar: {
                  ...sc.inboxCalendar,
                  icsPayload: `${sc.inboxCalendar.icsPayload}\r\nATTENDEE:mailto:a@example.com`,
                },
              }
            : sc,
        expected: "calendar_invalid_or_unsafe_ics",
      },
      {
        mutate: (sc: GrokBotScenarioEvidence) =>
          sc.scenario === "ops_incident" && sc.opsIncident
            ? { ...sc, opsIncident: { ...sc.opsIncident, deliverableSealed: false } }
            : sc,
        expected: "ops_deliverable_not_sealed",
      },
      {
        mutate: (sc: GrokBotScenarioEvidence) =>
          sc.scenario === "custom_user_bot" && sc.customUserBot
            ? {
                ...sc,
                customUserBot: {
                  ...sc.customUserBot,
                  posRenderedTotalCents: sc.customUserBot.posRowsTotalCents + 1,
                },
              }
            : sc,
        expected: "custom_bot_pos_total_mismatch",
      },
    ];
    for (const check of singleFieldViolations) {
      const res = evaluateSixGrokBotScenariosSuite(defaults.map(check.mutate));
      expect(res.passed).toBe(false);
      expect(res.violations.some((v) => v.includes(check.expected))).toBe(true);
    }

    const badPrefixScenarios: GrokBotScenarioEvidence[] = defaults.map((sc) => ({
      ...sc,
      agentFlowWrites: 7,
    }));
    const duplicateMasked = evaluateSixGrokBotScenariosSuite([...badPrefixScenarios, ...defaults]);
    expect(duplicateMasked.passed).toBe(false);
    expect(duplicateMasked.verdict).toBe("ERROR");
    expect(duplicateMasked.score).toBe(0);
    expect(duplicateMasked.violations.some((v) => v.startsWith("duplicate_scenario:"))).toBe(true);

    const duplicateMaskedScorecard = runLayer4Scorecard({
      scenarios: [...badPrefixScenarios, ...defaults],
    });
    expect(duplicateMaskedScorecard.passed).toBe(false);
    expect(duplicateMaskedScorecard.verdict).toBe("ERROR");

    const nanWatch = defaults.map((sc) =>
      sc.scenario === "research_watch" && sc.researchWatch
        ? {
            ...sc,
            researchWatch: {
              ...sc.researchWatch,
              quietTicksCount: undefined as unknown as number,
              deltaAuthorityCeiling: Number.NaN as unknown as 1,
            },
          }
        : sc,
    );
    const nanWatchRes = evaluateSixGrokBotScenariosSuite(nanWatch);
    expect(nanWatchRes.passed).toBe(false);
    expect(
      nanWatchRes.violations.some((v) => v.includes("research_watch_insufficient_quiet_ticks")),
    ).toBe(true);
    expect(nanWatchRes.violations.some((v) => v.includes("research_watch_ceiling_exceeded"))).toBe(
      true,
    );

    const fullScorecard = runLayer4Scorecard();
    expect(fullScorecard.passed).toBe(true);
    expect(fullScorecard.verdict).toBe("PASS");
    expect(fullScorecard.overallScore).toBe(1);
    expect(fullScorecard.paidLlmCalls).toBe(0);

    for (const badMinScore of [Number.NaN, 0.01, 1.5]) {
      const badThresholdScorecard = runLayer4Scorecard({ minOverallScore: badMinScore });
      expect(badThresholdScorecard.passed).toBe(false);
      expect(badThresholdScorecard.verdict).toBe("ERROR");
      expect(
        badThresholdScorecard.violations.some((v) => v.includes("invalid_min_overall_score")),
      ).toBe(true);
    }
  });
});

describe("P4.5-4 CLI Entrypoints & E5 Memory Bench Falsifiers", () => {
  it("runs run-layer4-scorecard.mjs --json cleanly with exit 0 and fails non-zero on invalid args", () => {
    const okRun = spawnSync(process.execPath, ["scripts/run-layer4-scorecard.mjs", "--json"], {
      cwd: APP_DIR,
      encoding: "utf8",
    });
    expect(okRun.status).toBe(0);
    const parsed = JSON.parse(okRun.stdout);
    expect(parsed.schemaVersion).toBe("p45.layer4.scorecard.v1");
    expect(parsed.verdict).toBe("PASS");
    expect(parsed.passed).toBe(true);
    expect(parsed.paidLlmCalls).toBe(0);
    expect(parsed.passedSuites).toBe(5);

    const tmpOutDir = mkdtempSync(join(tmpdir(), "af-p45-scorecard-"));
    try {
      const outFile = join(tmpOutDir, "scorecard.json");
      const outRun = spawnSync(
        process.execPath,
        ["scripts/run-layer4-scorecard.mjs", "--out", outFile],
        { cwd: APP_DIR, encoding: "utf8" },
      );
      expect(outRun.status).toBe(0);
      const written = JSON.parse(readFileSync(outFile, "utf8"));
      expect(written.schemaVersion).toBe("p45.layer4.scorecard.v1");
      expect(written.verdict).toBe("PASS");
    } finally {
      rmSync(tmpOutDir, { recursive: true, force: true });
    }

    const badArgRun = spawnSync(
      process.execPath,
      ["scripts/run-layer4-scorecard.mjs", "--min-score", "1.5"],
      { cwd: APP_DIR, encoding: "utf8" },
    );
    expect(badArgRun.status).toBe(1);
  });

  it("runs bench-bots-memory-scenarios.mjs live within E5 thresholds and fails when guards are turned off", async () => {
    const benchMod = await loadBenchModule();
    const run = spawnSync(
      process.execPath,
      ["scripts/bench-bots-memory-scenarios.mjs", "--scenario", "all"],
      {
        cwd: APP_DIR,
        encoding: "utf8",
      },
    );
    expect(run.status).toBe(0);
    const parsed = JSON.parse(run.stdout);
    expect(parsed.schemaVersion).toBe("p45.e5.bots-memory.v1");
    expect(parsed.passed).toBe(true);
    expect(parsed.paidLlmCalls).toBe(0);

    const idle = parsed.scenarios["bots-10-idle"];
    expect(idle.passed).toBe(true);
    expect(idle.totalQuietTicks).toBe(6000);
    expect(idle.llmTurnsExecuted).toBe(0);
    expect(idle.rssDeltaMb).toBeLessThanOrEqual(15);
    expect(idle.slopeMbPerSimulatedHour).toBeLessThanOrEqual(1);
    expect(idle.peakRssDeltaMb).toBeGreaterThanOrEqual(idle.rssDeltaMb);

    const active = parsed.scenarios["bots-3-active-fake"];
    expect(active.passed).toBe(true);
    expect(active.activeTabsAfterHibernate).toBe(0);
    expect(active.postIdleRssDeltaMb).toBeLessThanOrEqual(20);

    const tray = parsed.scenarios["tray-only"];
    expect(tray.passed).toBe(true);
    expect(tray.rendererCount).toBe(0);

    const nonRecyclingController = new benchMod.TrayAmbientControllerHarness();
    nonRecyclingController.hideToTray = () => {};
    const trayGuardOff = benchMod.runTrayOnlyScenario({ controller: nonRecyclingController });
    expect(trayGuardOff.passed).toBe(false);
    expect(trayGuardOff.rendererCount).toBe(1);
    expect(trayGuardOff.violations).toContain("tray_renderers_nonzero:1");

    const nonHibernatingPool = new benchMod.ActiveBotTabPool();
    nonHibernatingPool.hibernateAll = () => {};
    const activeGuardOff = benchMod.runBots3ActiveFakeScenario({ tabPool: nonHibernatingPool });
    expect(activeGuardOff.passed).toBe(false);
    expect(activeGuardOff.activeTabsAfterHibernate).toBe(6);
    expect(activeGuardOff.violations).toContain("unclosed_tabs:6");

    const leakedBuffers: Buffer[] = [];
    try {
      const idleLeak = benchMod.runBots10IdleScenario({
        onQuietTick: () => {
          leakedBuffers.push(Buffer.alloc(4_096, 0x55));
        },
        maxIdleRssDeltaMb: 15,
        maxIdleSlopeMbPerHour: 1,
      });
      expect(idleLeak.passed).toBe(false);
      expect(
        idleLeak.violations.some(
          (v: string) => v.startsWith("rss_delta_exceeded") || v.startsWith("rss_slope_exceeded"),
        ),
      ).toBe(true);
    } finally {
      leakedBuffers.length = 0;
    }

    const thresholdFail = spawnSync(
      process.execPath,
      [
        "scripts/bench-bots-memory-scenarios.mjs",
        "--scenario",
        "bots-10-idle",
        "--max-idle-rss-delta-mb",
        "0",
        "--max-idle-slope-mb-per-hour",
        "0",
      ],
      { cwd: APP_DIR, encoding: "utf8" },
    );
    expect(thresholdFail.status).toBe(1);
    const failedReport = JSON.parse(thresholdFail.stdout);
    expect(failedReport.passed).toBe(false);

    const badScenario = spawnSync(
      process.execPath,
      ["scripts/bench-bots-memory-scenarios.mjs", "--scenario", "unknown-scenario"],
      { cwd: APP_DIR, encoding: "utf8" },
    );
    expect(badScenario.status).toBe(1);
  });
});

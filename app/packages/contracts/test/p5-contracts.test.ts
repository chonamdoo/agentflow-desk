import { describe, expect, it } from "vitest";
import {
  BOT_TEMPLATE_CATEGORIES,
  BotTemplateListingV1Schema,
  FromALinkPreviewResultSchema,
  RoutineSafeDryRunResultSchema,
  SchedulePreviewRequestSchema,
  SchedulePreviewResponseSchema,
  VerifiedScopeReceiptSchema,
  WorkBoardRowSchema,
  WorkBoardSnapshotSchema,
} from "../src";

const SHA = "a".repeat(64);

describe("Phase-5 shared contracts (Wave 0)", () => {
  it("validates template gallery listings, From a link results, and safe routine dry-run", () => {
    expect(BOT_TEMPLATE_CATEGORIES.map((c) => c.id)).toContain("support_triage");
    const listing = BotTemplateListingV1Schema.parse({
      templateId: "pr_review",
      packId: "pr_review",
      packVersion: 1,
      galleryCategory: "coding",
      titleKo: "PR 리뷰",
      summaryKo: "PR 변경점을 점검하고 초안 코멘트를 작성합니다.",
      source: "builtin",
      sampleChatMd: "요약 샘플",
      firstStepsKo: ["대상 저장소를 확인합니다.", "승인 없이 외부에 쓰지 않습니다."],
      bundledSkills: [{ skillId: "pr-review-checklist", nameKo: "PR 리뷰 체크리스트" }],
      defaultTriggers: [{ label: "first_chat", whenKo: "PR 리뷰를 요청받을 때" }],
      integrations: [
        { slot: "github", displayName: "GitHub", requirement: "optional", state: "not_connected" },
      ],
    });
    expect(listing.templateId).toBe("pr_review");

    expect(
      FromALinkPreviewResultSchema.parse({
        ok: false,
        code: "redirect_blocked",
        messageKo: "리다이렉트는 허용되지 않습니다.",
      }).ok,
    ).toBe(false);

    const dryRunSample = {
      ok: true,
      botId: "bot-1",
      routineId: "bot-1:rt-1",
      routineRemainedPaused: true,
      externalWritesAttempted: 0,
      state: "NEEDS_YOU",
      summary:
        "정상(일시정지 유지 · 매일 09:00 · 재개 시 다음 예정 2026-12-07 09:00 Asia/Seoul) · 외부 쓰기 0건 · 실행 없음",
      dryRun: {
        result:
          "정상(일시정지 유지 · 매일 09:00 · 재개 시 다음 예정 2026-12-07 09:00 Asia/Seoul) · 외부 쓰기 0건 · 실행 없음",
        valid: true,
        wouldExecute: false,
        sideEffects: false,
        botRunCreated: false,
        providerInvoked: false,
        estopActive: false,
        botArchived: false,
        botPaused: false,
        paused: true,
        activeRunExists: false,
        inQuietHoursNow: false,
        firstChatPending: false,
        firstChatTriggered: false,
        scheduleMode: "daily",
        scheduleSummary: "매일 09:00",
        cron: "0 9 * * *",
        timezone: "Asia/Seoul",
        timezoneRule: "local",
        nextRunAtMs: null,
        nextScheduledSlotMs: 1_796_601_600_000,
        nextRunLabel: "2026-12-07 09:00 Asia/Seoul",
        missedPolicy: "run_once_on_wake",
        overlapPolicy: "skip",
        quietHours: { start: "22:00", end: "07:00", timezone: "Asia/Seoul" },
        critical: false,
        workflowId: null,
        deepDrill: false,
        promptPreview: "매일 PR 요약을 작성해 주세요.",
        warnings: ["routine_paused"],
        errors: [],
      },
    };
    const parsedDryRun = RoutineSafeDryRunResultSchema.parse(dryRunSample);
    expect(parsedDryRun.externalWritesAttempted).toBe(0);
    expect(parsedDryRun.dryRun.botRunCreated).toBe(false);
    expect(parsedDryRun.dryRun.providerInvoked).toBe(false);
    expect(parsedDryRun.dryRun.timezoneRule).toBe("local");
    expect(
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        dryRun: { ...dryRunSample.dryRun, timezoneRule: "legacy" },
      }).dryRun.timezoneRule,
    ).toBe("legacy");
    expect(
      RoutineSafeDryRunResultSchema.safeParse({
        ...dryRunSample,
        dryRun: { ...dryRunSample.dryRun, timezoneRule: "utc" },
      }).success,
    ).toBe(false);
    expect(
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        dryRun: { ...dryRunSample.dryRun, workflowId: "wf-1" },
      }).dryRun.workflowId,
    ).toBe("wf-1");
    for (const field of [
      "timezoneRule",
      "botPaused",
      "inQuietHoursNow",
      "firstChatPending",
      "firstChatTriggered",
      "critical",
      "workflowId",
    ]) {
      const { [field]: _omitted, ...dryRun } = dryRunSample.dryRun as Record<string, unknown>;
      expect(RoutineSafeDryRunResultSchema.safeParse({ ...dryRunSample, dryRun }).success).toBe(
        field === "timezoneRule",
      );
    }
    expect(
      RoutineSafeDryRunResultSchema.safeParse({
        ...dryRunSample,
        dryRun: { ...dryRunSample.dryRun, unknownField: true },
      }).success,
    ).toBe(false);

    expect(
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        ok: false,
        state: "FAILED",
        dryRun: {
          ...dryRunSample.dryRun,
          valid: false,
          cron: null,
          nextScheduledSlotMs: null,
          nextRunLabel: null,
          quietHours: null,
          warnings: [],
          errors: ["invalid_cron"],
        },
      }).dryRun.quietHours,
    ).toBeNull();

    const quietNoTz = RoutineSafeDryRunResultSchema.parse({
      ...dryRunSample,
      routineRemainedPaused: false,
      state: "DONE",
      dryRun: {
        ...dryRunSample.dryRun,
        wouldExecute: true,
        paused: false,
        nextRunAtMs: 1_796_601_600_000,
        quietHours: { start: "22:00", end: "07:00" },
        warnings: [],
      },
    });
    expect(quietNoTz.dryRun.quietHours).toEqual({ start: "22:00", end: "07:00" });
    expect(quietNoTz.dryRun.nextRunAtMs).toBe(1_796_601_600_000);

    expect(
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        state: "ESTOPPED",
        dryRun: {
          ...dryRunSample.dryRun,
          estopActive: true,
          warnings: ["estop_active", "routine_paused"],
        },
      }).state,
    ).toBe("ESTOPPED");

    expect(() =>
      RoutineSafeDryRunResultSchema.parse({
        ok: true,
        botId: "bot-1",
        routineId: "rt-1",
        runId: "run-1",
        routineRemainedPaused: true,
        externalWritesAttempted: 0,
        state: "DONE",
        summary: "Legacy shape",
      }),
    ).toThrow();
    expect(() =>
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        externalWritesAttempted: 1,
      }),
    ).toThrow();
    expect(() =>
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        dryRun: { ...dryRunSample.dryRun, sideEffects: true },
      }),
    ).toThrow();
    expect(() =>
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        dryRun: { ...dryRunSample.dryRun, botRunCreated: true },
      }),
    ).toThrow();
    expect(() =>
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        dryRun: { ...dryRunSample.dryRun, providerInvoked: true },
      }),
    ).toThrow();
    expect(() =>
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        extraField: "unexpected",
      }),
    ).toThrow();
    expect(() =>
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        dryRun: { ...dryRunSample.dryRun, extraNested: "unexpected" },
      }),
    ).toThrow();
    expect(() =>
      RoutineSafeDryRunResultSchema.parse({
        ...dryRunSample,
        dryRun: {
          ...dryRunSample.dryRun,
          quietHours: { start: "22:00", end: "07:00", extraQh: true },
        },
      }),
    ).toThrow();
  });

  it("enforces discriminated truth union on WorkBoardRow without shared done boolean and validates Review Alpha receipt", () => {
    const afRow = WorkBoardRowSchema.parse({
      truth: "af",
      rowId: "af:run-1",
      bucket: "in_progress",
      botId: "bot-1",
      delegationId: "del-1",
      projectId: "proj-1",
      afRunId: "run-1",
      cardKey: "bot:step-1",
      cardState: "WORKING",
      title: "Fix parity",
      unread: false,
      updatedAt: 1000,
    });
    expect(afRow.truth).toBe("af");

    expect(() =>
      WorkBoardRowSchema.parse({
        truth: "bot",
        rowId: "bot:run-2",
        bucket: "closed",
        botId: "bot-1",
        runId: "run-2",
        botRunState: "DONE",
        deliverableSealed: true,
        done: true,
        title: "Daily summary",
        unread: false,
        updatedAt: 2000,
      }),
    ).toThrow();

    const snap = WorkBoardSnapshotSchema.parse({
      kind: "snapshot",
      epoch: 1,
      seq: 0,
      asOf: 2000,
      workingCount: 1,
      needsYouCount: 0,
      bots: [
        {
          botId: "bot-1",
          displayName: "Ops Bot",
          workingCount: 1,
          needsYouCount: 0,
          activeRing: true,
          estopped: false,
        },
      ],
      rows: [afRow],
      nextCursor: null,
    });
    expect(snap.epoch).toBe(1);

    const receipt = VerifiedScopeReceiptSchema.parse({
      verifiedScope: [
        {
          check: "cargo test --workspace",
          gitSha: "162f571a",
          environment: "macOS arm64",
          result: "38/38 passed",
        },
      ],
      unverifiedScope: [
        {
          check: "E4",
          reason: "Not defined in P4-BOT-PLATFORM.md",
        },
      ],
    });
    expect(receipt.verifiedScope).toHaveLength(1);
    expect(SHA).toHaveLength(64);
  });

  it("validates shared work-board snapshot fixture strictly against WorkBoardSnapshotSchema", () => {
    const fixture = {
      kind: "snapshot",
      epoch: 1,
      seq: 1,
      asOf: 1766361600000,
      workingCount: 1,
      needsYouCount: 1,
      bots: [
        {
          botId: "bot-alpha",
          displayName: "Alpha Bot",
          workingCount: 1,
          needsYouCount: 1,
          activeRing: true,
          estopped: false,
        },
      ],
      rows: [
        {
          truth: "bot",
          rowId: "bot:run-2",
          bucket: "needs_you",
          botId: "bot-alpha",
          runId: "run-2",
          botRunState: "WAITING_APPROVAL",
          deliverableSealed: false,
          title: "Daily Digest",
          unread: false,
          updatedAt: 1766361590000,
          stopReason: null,
        },
        {
          truth: "bot",
          rowId: "bot:run-1",
          bucket: "in_progress",
          botId: "bot-alpha",
          runId: "run-1",
          botRunState: "RUNNING",
          deliverableSealed: false,
          title: "Alpha Bot",
          unread: false,
          updatedAt: 1766361580000,
          stopReason: {
            kind: "human_hold",
            mode: "paused",
          },
        },
      ],
      nextCursor:
        "1766361580000:2:5b82ab52bb5b17b409181375d05a7d0daa61334e73ec1acdf569872f1bf3bd76:bot:run-1",
    };
    const parsed = WorkBoardSnapshotSchema.parse(fixture);
    expect(parsed.kind).toBe("snapshot");
    expect(parsed.rows).toHaveLength(2);
    expect(parsed.rows.every((row) => row.truth === "bot" && row.unread === false)).toBe(true);
    expect(parsed.nextCursor).toBe(
      "1766361580000:2:5b82ab52bb5b17b409181375d05a7d0daa61334e73ec1acdf569872f1bf3bd76:bot:run-1",
    );
  });

  it("validates strict stateless schedule preview request and response contracts", () => {
    const local = { timezoneRule: "local", timezone: "Asia/Seoul" };
    const daily = { ...local, scheduleMode: "daily", timeOfDay: "09:00" };
    const weekly = { ...daily, scheduleMode: "weekly" };
    const interval = { ...local, scheduleMode: "interval" };
    for (const input of [
      daily,
      { ...daily, scheduleMode: "weekdays", timezone: "Asia/Kolkata" },
      { ...weekly, daysOfWeek: ["mon", "wed"] },
      { ...weekly, daysOfWeek: ["1", "3"] },
      { ...daily, scheduleMode: "monthly", dayOfMonth: 31 },
      { ...interval, intervalMinutes: 1440 },
      { ...interval, intervalHours: 24 },
      { ...local, timezone: "America/New_York", scheduleMode: "custom", cron: "*/15 2 * * *" },
    ]) {
      expect(SchedulePreviewRequestSchema.parse(input)).toEqual(input);
    }

    for (const bad of [
      { ...daily, afterMs: 1_700_000_000_000 },
      { ...daily, nowMs: 1_700_000_000_000 },
      { ...daily, count: 3 },
      { ...daily, timezoneRule: "legacy" },
      { ...daily, timezone: "UTC+05:30" },
      { ...daily, timezone: "+05:30" },
      { ...daily, timezone: "Invalid/Zone" },
      { ...daily, timeOfDay: "9:00" },
      { ...daily, cron: "0 9 * * *" },
      { ...weekly, daysOfWeek: [] },
      { ...weekly, daysOfWeek: ["7"] },
      { ...daily, scheduleMode: "monthly", dayOfMonth: 32 },
      { ...interval, intervalMinutes: 15, intervalHours: 1 },
      { ...interval, intervalMinutes: 1441 },
      { ...interval, intervalHours: 25 },
      { ...local, scheduleMode: "custom", cron: "0 0 9 * * *" },
      { ...daily, scheduleMode: "custom", cron: "0 9 * * *" },
      { ...local, scheduleMode: "off" },
    ]) {
      expect(SchedulePreviewRequestSchema.safeParse(bad).success, JSON.stringify(bad)).toBe(false);
    }

    for (const response of [
      { ...local, nextRunsMs: [] },
      {
        ...local,
        timezone: "America/New_York",
        nextRunsMs: [
          Date.parse("2026-03-08T07:00:00.000Z"),
          Date.parse("2026-03-09T06:00:00.000Z"),
          Date.parse("2026-03-09T06:15:00.000Z"),
        ],
      },
    ]) {
      expect(SchedulePreviewResponseSchema.parse(response)).toEqual(response);
    }
    for (const bad of [
      { ...local, timezoneRule: "legacy", nextRunsMs: [1000] },
      { ...local, timezone: "UTC+05:30", nextRunsMs: [1000] },
      { ...local, nextRunsMs: [1000, 2000, 3000, 4000] },
      { ...local, nextRunsMs: [2000, 2000] },
      { ...local, nextRunsMs: [3000, 2000] },
      { ...local, nextRunsMs: [8_640_000_000_000_001] },
      { ...local, nextRunsMs: [1000], extra: true },
    ]) {
      expect(SchedulePreviewResponseSchema.safeParse(bad).success, JSON.stringify(bad)).toBe(false);
    }
  });
});

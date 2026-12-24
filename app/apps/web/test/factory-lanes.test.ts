import { describe, expect, it } from "vitest";
import { stopReasonText, workTypeName } from "@/components/factory/meta";
import { place } from "@/components/factory/pipeline-diagram";
import { stepTrail } from "@/components/factory-view/step-trail";
import { httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";
import { IDLE_REFRESH_MS, readyForYouCount, statusRefreshMs } from "@/lib/factory";
import { t } from "@/lib/i18n";

const projectId = "p-lanes";

function rustItem(id: string, workType: string | null, data: Record<string, unknown>) {
  return {
    id,
    stage: data.stage,
    workKey: `issue:${id}`,
    updatedAt: "2026-12-16T09:00:00Z",
    item: { title: id, work_type: workType, data },
  };
}

async function statusOf(items: unknown[]) {
  const body = {
    projectId,
    loop: {
      projectId,
      state: "idle",
      loop: {
        mode: "software_factory",
        worker: { attached: true, reason: "" },
        spendToday: 0,
      },
    },
    items,
    worker: { attached: true, reason: "" },
  };
  const answer = async <T>(parse?: (v: unknown) => T) => (parse ? parse(body) : body) as T;
  const fetcher: Fetcher = {
    get: (_path, parse) => answer(parse),
    call: (_method, _path, _body, parse) => answer(parse),
    post: (_path, _body, parse) => answer(parse),
    raw: async () => new Response(null),
  };
  return httpFactoryApi(fetcher).status(projectId);
}

const STAGES: Array<[string, Record<string, unknown>, string]> = [
  ["candidate", { stage: "candidate" }, "intake"],
  ["queued", { stage: "queued" }, "implement"],
  ["building", { stage: "building" }, "implement"],
  ["verifying", { stage: "verifying", substage: "gates" }, "review"],
  ["held-building", { stage: "held", previous: { stage: "building" } }, "implement"],
  ["held-verifying", { stage: "held", previous: { stage: "verifying" } }, "review"],
  ["held-ready", { stage: "held", previous: { stage: "ready" } }, "merge"],
  ["ready", { stage: "ready" }, "merge"],
  ["watching", { stage: "watching" }, "merge"],
];

const TYPES: Array<[string | null, string]> = [
  ["bug", "bug"],
  ["feature", "feature"],
  ["docs", "docs"],
  ["chore", "other"],
  ["refactor", "other"],
  ["security", "other"],
  [null, "other"],
  ["mystery", "other"],
];

describe("real-server items on the factory diagram (#3267)", () => {
  it.each(TYPES)("places %s work by the server's type and stage", async (workType, lane) => {
    const status = await statusOf(STAGES.map(([id, data]) => rustItem(id, workType, data)));
    const drawn = [...status.backlog, ...status.inProgress];
    expect(
      drawn
        .map((w) => [w.id, w.workType ?? null, place(w).lane, place(w).node, w.step === "queued"])
        .sort(),
    ).toEqual(
      STAGES.map(([id, , node]) => [
        id,
        workType,
        node === "intake" ? null : lane,
        node,
        id === "queued",
      ]).sort(),
    );
  });

  it("lists watched merges without raising any count or the refresh rate", async () => {
    const status = await statusOf([rustItem("watched", "chore", { stage: "watching" })]);
    expect(status.inProgress.map((w) => w.id)).toEqual(["watched"]);
    expect([
      status.activeSessions,
      status.wip.openPrs,
      readyForYouCount(status.inProgress),
      statusRefreshMs(status),
    ]).toEqual([0, 0, 0, IDLE_REFRESH_MS]);
  });

  it("keeps a feature whose design waits for a person on Analyze", async () => {
    const waiting = (id: string, workType: string) => {
      const row = rustItem(id, workType, { stage: "building", run: null });
      const specApproval = { state: "pending", decidedAt: null, feedback: null, rounds: 0 };
      return { ...row, item: { ...row.item, specApproval } };
    };
    const status = await statusOf([waiting("a", "feature"), waiting("b", "bug")]);
    expect(status.inProgress.map((w) => [w.id, place(w).node]).sort()).toEqual([
      ["a", "analyze"],
      ["b", "implement"],
    ]);
  });

  it("names why an item stopped in words, keeping an unknown code as sent", async () => {
    const failed = (id: string, data: Record<string, unknown>, reason?: string) => {
      const row = rustItem(id, "chore", { stage: "failed", aborted_by_human: false, ...data });
      return { ...row, item: { ...row.item, reason } };
    };
    const status = await statusOf([
      failed("person", { code: "run_aborted", aborted_by_human: true }),
      failed("run", { code: "run_failed" }, ""),
      failed("start", { code: "dirty_leader" }),
    ]);
    expect(
      Object.fromEntries(status.recent.map((w) => [w.id, stopReasonText(w.stage, w.reason)])),
    ).toEqual({
      person: t("factory.reason.stoppedByPerson"),
      run: t("factory.reason.runFailed"),
      start: t("factory.reason.startRefused", { code: "dirty_leader" }),
    });
    expect(stopReasonText("failed", "")).toBeNull();
  });

  it("names a type the screen has no label for", () => {
    expect([null, "mystery", "constructor", "chore"].map(workTypeName)).toEqual([
      t("factory.type.none"),
      "mystery",
      "constructor",
      t("factory.type.chore"),
    ]);
  });

  it("marks the trail where the diagram draws the item", () => {
    const marks = (trail: ReturnType<typeof stepTrail>) => trail.map((s) => [s.step, s.mark]);
    expect(marks(stepTrail({ type: null, step: "implement", stage: "building" }))).toEqual([
      ["intake", "done"],
      ["implement", "current"],
      ["review", "next"],
      ["merge", "next"],
    ]);
    expect(marks(stepTrail({ type: "bug", step: "queued", stage: "backlog" })).slice(0, 3)).toEqual(
      [
        ["intake", "done"],
        ["reproduce", "next"],
        ["implement", "current"],
      ],
    );
  });
});

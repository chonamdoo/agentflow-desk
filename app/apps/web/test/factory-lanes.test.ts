import { describe, expect, it } from "vitest";
import { place } from "@/components/factory/pipeline-diagram";
import { httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";
import { IDLE_REFRESH_MS, readyForYouCount, statusRefreshMs } from "@/lib/factory";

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
});

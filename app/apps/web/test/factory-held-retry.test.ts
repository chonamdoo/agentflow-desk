import { type FactoryRetryMode, stoppedRetry } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";

const at = "2026-12-25T09:00:00.000Z";
const prRef = {
  number: 71,
  url: "https://github.com/acme/app/pull/71",
  head_sha: "abc123",
};
const expectedPr = {
  number: 71,
  url: "https://github.com/acme/app/pull/71",
  state: "open" as const,
};

function heldEntry(id: string, data: Record<string, unknown>) {
  return {
    id,
    stage: "held",
    workKey: "issue:71",
    item: {
      id,
      issue: {
        repo: "acme/app",
        number: 71,
        title: "Held item",
        author: "owner",
        labels: ["af-factory"],
        created_at: 1_700_000_000,
      },
      work_type: "feature",
      trust: "trusted",
      last_request_id: "req-71",
      protected_touched: false,
      retry_count: 0,
      data,
    },
    createdAt: at,
    updatedAt: at,
  };
}

function fetcherFor(body: unknown): Fetcher {
  return {
    get: async <T>(path: string, parse?: (v: unknown) => T) => {
      const payload = path === "/snapshot" ? { projects: [] } : body;
      return (parse ? parse(payload) : payload) as T;
    },
    call: async <T>(_m: string, _p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    post: async <T>(_p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    raw: async () => new Response(null),
  };
}

function listPayload(entry: ReturnType<typeof heldEntry>) {
  return {
    projectId: "p-1",
    loop: {
      projectId: "p-1",
      state: "idle",
      loop: {
        mode: "software_factory",
        worker: { attached: true, reason: "" },
        pausedReason: null,
        spendToday: 0,
        consecutiveFailures: 0,
        lastPassAt: at,
      },
      updatedAt: at,
    },
    items: [entry],
    worker: { attached: true, reason: "" },
  };
}

function detailPayload(entry: ReturnType<typeof heldEntry>) {
  return {
    ...entry,
    projectId: "p-1",
    stageDurations: [],
    totalDurationMs: 0,
  };
}

const cases: Array<{
  name: string;
  data: Record<string, unknown>;
  expectedHeldRetry: FactoryRetryMode | null;
  expectedPr: typeof expectedPr | null;
  expectedRetry: {
    mode: FactoryRetryMode;
    pr: typeof expectedPr | null;
    label: null;
  } | null;
}> = [
  {
    name: "verifying with PR (too_large)",
    data: {
      stage: "held",
      reason: "too_large",
      previous: {
        stage: "verifying",
        substage: "gates",
        run: "run-71",
        done_sha: "abc123",
        pr: prRef,
        gates: null,
        ci_wait_since: null,
      },
    },
    expectedHeldRetry: "rereview",
    expectedPr,
    expectedRetry: { mode: "rereview", pr: expectedPr, label: null },
  },
  {
    name: "verifying with PR (protected_path)",
    data: {
      stage: "held",
      reason: "protected_path",
      previous: {
        stage: "verifying",
        substage: "gates",
        run: "run-71",
        done_sha: "abc123",
        pr: prRef,
        gates: null,
        ci_wait_since: null,
      },
    },
    expectedHeldRetry: "rereview",
    expectedPr,
    expectedRetry: { mode: "rereview", pr: expectedPr, label: null },
  },
  {
    name: "ready with PR (issue_closed)",
    data: {
      stage: "held",
      reason: "issue_closed",
      previous: {
        stage: "ready",
        run: "run-71",
        done_sha: "abc123",
        pr: prRef,
        head_sha: "abc123",
      },
    },
    expectedHeldRetry: "rereview",
    expectedPr,
    expectedRetry: { mode: "rereview", pr: expectedPr, label: null },
  },
  {
    name: "verifying without PR (publish_failed)",
    data: {
      stage: "held",
      reason: "publish_failed",
      previous: {
        stage: "verifying",
        substage: "publish",
        run: "run-71",
        done_sha: "abc123",
        pr: null,
        gates: null,
        ci_wait_since: null,
      },
    },
    expectedHeldRetry: "rebuild",
    expectedPr: null,
    expectedRetry: { mode: "rebuild", pr: null, label: null },
  },
  {
    name: "building with run null and run_confirmed_absent true",
    data: {
      stage: "held",
      reason: "item_budget",
      previous: {
        stage: "building",
        request_id: "req-71",
        run: null,
        run_confirmed_absent: true,
      },
    },
    expectedHeldRetry: "rebuild",
    expectedPr: null,
    expectedRetry: { mode: "rebuild", pr: null, label: null },
  },
  {
    name: "building with active run",
    data: {
      stage: "held",
      reason: "needs_human",
      previous: {
        stage: "building",
        request_id: "req-71",
        run: "run-71",
        run_confirmed_absent: false,
      },
    },
    expectedHeldRetry: null,
    expectedPr: null,
    expectedRetry: null,
  },
  {
    name: "building with active run even if run_confirmed_absent true",
    data: {
      stage: "held",
      reason: "needs_human",
      previous: {
        stage: "building",
        request_id: "req-71",
        run: "run-71",
        run_confirmed_absent: true,
      },
    },
    expectedHeldRetry: null,
    expectedPr: null,
    expectedRetry: null,
  },
  {
    name: "building with run null and run_confirmed_absent false",
    data: {
      stage: "held",
      reason: "issue_closed",
      previous: {
        stage: "building",
        request_id: "req-71",
        run: null,
        run_confirmed_absent: false,
      },
    },
    expectedHeldRetry: null,
    expectedPr: null,
    expectedRetry: null,
  },
  {
    name: "building with run null and run_confirmed_absent omitted",
    data: {
      stage: "held",
      reason: "issue_closed",
      previous: {
        stage: "building",
        request_id: "req-71",
        run: null,
      },
    },
    expectedHeldRetry: null,
    expectedPr: null,
    expectedRetry: null,
  },
  {
    name: "missing previous (legacy)",
    data: {
      stage: "held",
      reason: "needs_human",
    },
    expectedHeldRetry: null,
    expectedPr: null,
    expectedRetry: null,
  },
  {
    name: "unknown previous stage",
    data: {
      stage: "held",
      reason: "needs_human",
      previous: { stage: "unknown" },
    },
    expectedHeldRetry: null,
    expectedPr: null,
    expectedRetry: null,
  },
  {
    name: "verifying with malformed PR",
    data: {
      stage: "held",
      reason: "ci_red",
      previous: {
        stage: "verifying",
        substage: "ci",
        run: "run-71",
        done_sha: "abc123",
        pr: { number: 71 },
        gates: null,
        ci_wait_since: null,
      },
    },
    expectedHeldRetry: null,
    expectedPr: null,
    expectedRetry: null,
  },
  {
    name: "ready with missing PR",
    data: {
      stage: "held",
      reason: "issue_closed",
      previous: {
        stage: "ready",
        run: "run-71",
        done_sha: "abc123",
        head_sha: "abc123",
      },
    },
    expectedHeldRetry: null,
    expectedPr: null,
    expectedRetry: null,
  },
];

describe("held item retry adaptation and stoppedRetry", () => {
  it.each(cases)(
    "$name",
    async ({ data, expectedHeldRetry, expectedPr: wantPr, expectedRetry }) => {
      const entry = heldEntry("item-71", data);

      const status = await httpFactoryApi(fetcherFor(listPayload(entry))).status("p-1");
      const listed = status.inProgress[0];
      if (!listed) throw new Error("expected held item in inProgress");
      expect(listed.stage).toBe("escalated");
      expect(listed.heldRetry).toBe(expectedHeldRetry);
      expect(listed.pr).toEqual(wantPr);
      expect(stoppedRetry(listed)).toEqual(expectedRetry);

      const detailRes = await httpFactoryApi(fetcherFor(detailPayload(entry))).item(
        "p-1",
        "item-71",
      );
      const detail = detailRes.item;
      expect(detail.stage).toBe("escalated");
      expect(detail.heldRetry).toBe(expectedHeldRetry);
      expect(detail.pr).toEqual(wantPr);
      expect(stoppedRetry(detail)).toEqual(expectedRetry);
    },
  );
});

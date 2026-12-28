import type { SelfImprovementProposal, SelfImprovementState } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SelfImprovementSection } from "@/components/project/self-improvement";
import { ApiRequestError } from "@/lib/api";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { httpSelfImprovementApi } from "@/lib/api/self-improvement-api";
import { renderWithClient } from "./utils";

const PROPOSAL: SelfImprovementProposal = {
  id: "p-1",
  kind: "skill",
  deviceClass: "B",
  status: "draft",
  cue: "The same check failed twice",
  lesson: `Run the lint first ${"long".repeat(60)}`,
  evidence: ["run-1 failed", "run-2 failed"],
  removeWhen: "the lint runs by itself",
  modelObserved: "unseen-model-9",
  reviewStatus: "pending",
  reviewedBy: null,
  cancelReason: null,
  payload: {},
};

const STATE: SelfImprovementState = {
  settings: { enabled: true, captureReviewLessons: false },
  proposals: [PROPOSAL],
  lessons: [
    {
      id: "l-1",
      text: "Quote paths",
      occurrenceCount: 3,
      occurrenceCountLowerBound: true,
      lastSeenAt: "2026-12-03T06:00:00Z",
    },
  ],
};

function setup(
  first: SelfImprovementState = STATE,
  overrides: Partial<ReturnType<typeof createMockClient>["selfImprovement"]> = {},
) {
  let state = first;
  const client = createMockClient();
  const api = {
    get: vi.fn(async () => state),
    refresh: vi.fn(async () => {
      state = STATE;
    }),
    review: vi.fn(async () => {
      const reviewed = {
        ...PROPOSAL,
        reviewStatus: "reviewed",
        payload: { lastReview: { decision: "approve_draft" } },
      };
      state = { ...state, proposals: [reviewed] };
      return reviewed;
    }),
    dismiss: vi.fn(async () => {
      const hidden = { ...PROPOSAL, status: "dismissed" };
      state = { ...state, proposals: [hidden] };
      return hidden;
    }),
    exportDraft: vi.fn(async () => ({ targetPath: "skills/a.md", markdown: "# draft" })),
    forgetLesson: vi.fn(async () => {
      state = { ...state, lessons: [] };
    }),
    ...overrides,
  };
  const updateSettings = vi.fn(async (patch: { selfImprovement?: object }) => {
    state = {
      ...state,
      settings: { ...state.settings, ...patch.selfImprovement },
    };
  });
  Object.assign(client, { selfImprovement: api, updateSettings });
  renderWithClient(<SelfImprovementSection projectId="proj-1" />, client);
  return { ...api, updateSettings };
}

async function pick(label: string, option: string) {
  const trigger = await screen.findByRole("combobox", { name: label });
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.keyDown(await screen.findByRole("option", { name: option }), { key: "Enter" });
  await waitFor(() => expect(screen.queryByRole("option")).toBeNull());
}

const save = () => screen.getByRole("button", { name: "Save review" }) as HTMLButtonElement;

describe("self-improvement drafts and lessons", () => {
  it("shows only the switch while it is off, and turns it on", async () => {
    const api = setup({ ...STATE, settings: { enabled: false, captureReviewLessons: false } });
    fireEvent.click(await screen.findByRole("switch", { name: "Gather drafts" }));
    expect(screen.queryByText(PROPOSAL.cue)).toBeNull();
    expect(await screen.findByText(PROPOSAL.cue)).toBeTruthy();
    expect(api.updateSettings).toHaveBeenCalledExactlyOnceWith({
      selfImprovement: { enabled: true },
    });
  });

  it("gathers again from an empty list", async () => {
    const api = setup({ ...STATE, proposals: [], lessons: [] });
    expect(await screen.findByText(/No drafts yet/)).toBeTruthy();
    expect(screen.getByText("No lessons yet.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Gather again" }));
    expect(await screen.findByText(PROPOSAL.cue)).toBeTruthy();
    expect(api.refresh).toHaveBeenCalledExactlyOnceWith("proj-1");
  });

  it("saves a review only after the reviewer answers both questions", async () => {
    const api = setup();
    expect(await screen.findByText(/unseen-model-9/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Review" }));
    expect(save().disabled).toBe(true);
    await pick("Decision", "Good draft");
    expect(save().disabled).toBe(true);
    fireEvent.submit(save().closest("form") as HTMLFormElement);
    expect(api.review).not.toHaveBeenCalled();

    await pick("Which kind of part does this change?", "B: removable helper");
    fireEvent.click(save());
    expect(await screen.findByText("Reviewed")).toBeTruthy();
    expect(screen.getByText("Good draft")).toBeTruthy();
    expect(api.review).toHaveBeenCalledExactlyOnceWith("proj-1", "p-1", {
      decision: "approve_draft",
      confirmedDeviceClass: "B",
    });
  });

  it.each([
    ["A", "Kind of part: A: permanent core"],
    ["class-from-later", "Kind of part: Not sure"],
  ])("shows the recorded kind %s in words", async (deviceClass, text) => {
    setup({ ...STATE, proposals: [{ ...PROPOSAL, deviceClass }] });
    expect(await screen.findByText(text)).toBeTruthy();
    expect(screen.queryByText(/class-from-later/)).toBeNull();
  });

  it("explains a refused review and keeps the answers", async () => {
    setup(STATE, {
      review: vi.fn(async () => {
        throw new ApiRequestError(403, "self_approval_forbidden", "raw");
      }),
    });
    fireEvent.click(await screen.findByRole("button", { name: "Review" }));
    await pick("Decision", "Good draft");
    await pick("Which kind of part does this change?", "B: removable helper");
    fireEvent.click(save());
    expect((await screen.findByRole("alert")).textContent).toContain("You wrote this draft");
    expect(save().disabled).toBe(false);
    expect(screen.queryByText("Reviewed")).toBeNull();
  });

  it("hides a draft and forgets a lesson", async () => {
    const api = setup();
    fireEvent.click(await screen.findByRole("button", { name: "Hide" }));
    expect(await screen.findByText("Hidden")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Review" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Forget: Quote paths" }));
    expect(await screen.findByText("No lessons yet.")).toBeTruthy();
    expect(api.dismiss).toHaveBeenCalledExactlyOnceWith("proj-1", "p-1");
    expect(api.forgetLesson).toHaveBeenCalledExactlyOnceWith("proj-1", "l-1");
  });

  it("says the server is unreachable and recovers on retry", async () => {
    setup(STATE, {
      get: vi.fn(async () => STATE).mockRejectedValueOnce(new ApiRequestError(0, "network", "raw")),
    });
    expect((await screen.findByRole("alert")).textContent).toContain("Couldn't reach the server");
    expect(screen.queryByText("No lessons yet.")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(PROPOSAL.cue)).toBeTruthy();
  });
});

describe("self-improvement over HTTP", () => {
  it("calls the server's routes", async () => {
    const calls: unknown[][] = [];
    const reply = (...args: unknown[]) => {
      calls.push(args.filter((arg) => typeof arg !== "function"));
      const parse = args.findLast((arg) => typeof arg === "function") as (v: unknown) => unknown;
      return Promise.resolve(parse({ proposal: PROPOSAL }));
    };
    const api = httpSelfImprovementApi({ post: reply, call: reply } as unknown as Fetcher);
    await api.refresh("p/1");
    await api.review("p/1", "x", { decision: "reject", confirmedDeviceClass: "J" });
    await api.dismiss("p/1", "x");
    await api.forgetLesson("p/1", "l");
    const root = "/projects/p%2F1/self-improvement";
    expect(calls).toEqual([
      [`${root}/refresh`, { mode: "auto" }],
      [`${root}/proposals/x/review`, { decision: "reject", confirmedDeviceClass: "J" }],
      ["PATCH", `${root}/proposals/x`, { status: "dismissed" }],
      ["DELETE", `${root}/lessons/l`, undefined],
    ]);
  });

  it("parses skipped refresh result with reasonCode", async () => {
    const api = httpSelfImprovementApi({
      post: async () => ({ status: "skipped", reasonCode: "general_project" }),
    } as unknown as Fetcher);
    await expect(api.refresh("p/1")).resolves.toEqual({
      status: "skipped",
      reasonCode: "general_project",
    });
  });

  it.each([
    ["general_project", "Automatic code improvement is skipped for general projects."],
    [
      "mixed_scope_unenforceable",
      "Automatic code improvement is skipped because the mixed project code scope can't be enforced.",
    ],
    ["git_unavailable", "Automatic code improvement is skipped because Git is unavailable."],
    [
      "outside_code_scope",
      "Automatic code improvement is skipped because changes are outside the allowed code scope.",
    ],
  ] as const)("shows calm status notice when refresh is skipped (%s)", async (reasonCode, copy) => {
    setup(
      { ...STATE, proposals: [], lessons: [] },
      {
        refresh: vi.fn(async () => ({ status: "skipped", reasonCode })),
      },
    );
    fireEvent.click(await screen.findByRole("button", { name: "Gather again" }));
    const notice = await screen.findByTestId("self-improvement-skipped");
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.textContent).toContain(copy);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("tolerates unknown future skip reasonCode with server message fallback", async () => {
    setup(
      {
        ...STATE,
        proposals: [],
        lessons: [],
        status: "skipped",
        reasonCode: "future_server_reason",
        message: "Skipped by future rule.",
      },
      {
        refresh: vi.fn(async () => ({
          status: "skipped",
          reasonCode: "future_server_reason",
          message: "Skipped by future rule.",
        })),
      },
    );
    const notice = await screen.findByTestId("self-improvement-skipped");
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.getAttribute("data-reason-code")).toBe("future_server_reason");
    expect(notice.textContent).toContain("Skipped by future rule.");
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

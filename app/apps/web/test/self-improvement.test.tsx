import type { SelfImprovementProposal, SelfImprovementState } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SelfImprovementSection } from "@/components/project/self-improvement";
import { ApiRequestError } from "@/lib/api";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { httpSelfImprovementApi } from "@/lib/api/self-improvement-api";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

afterEach(() => {
  useConnectionStore.setState({ hostInstanceId: null });
});

function HostScopedSelfImprovement({ projectId }: { projectId: string }) {
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  return <SelfImprovementSection key={`${hostInstanceId}:${projectId}`} projectId={projectId} />;
}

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
  props: { readOnly?: boolean; archived?: boolean } = {},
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
    addLesson: vi.fn(async (_projectId: string, input: { text: string; sourceRef?: string }) => {
      const created = {
        id: "l-new",
        text: input.text,
        sourceRef: input.sourceRef ?? null,
        occurrenceCount: 1,
        occurrenceCountLowerBound: false,
        lastSeenAt: "2026-12-29T00:00:00Z",
      };
      state = { ...state, lessons: [...state.lessons, created] };
      return created;
    }),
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
  renderWithClient(<SelfImprovementSection projectId="proj-1" {...props} />, client);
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

  it("adds a manual lesson separately from refresh and reloads the list", async () => {
    const api = setup({ ...STATE, settings: { enabled: true, captureReviewLessons: true } });
    fireEvent.click(await screen.findByTestId("self-improvement-lesson-add-toggle"));
    const input = screen.getByTestId("self-improvement-lesson-input") as HTMLTextAreaElement;
    const submit = screen.getByTestId("self-improvement-lesson-save") as HTMLButtonElement;
    expect(submit.disabled).toBe(true);
    fireEvent.change(input, { target: { value: "  Deploy only in the morning  " } });
    expect(submit.disabled).toBe(false);
    fireEvent.click(submit);
    expect(await screen.findByText("Deploy only in the morning")).toBeTruthy();
    expect(screen.getByText("Added by you")).toBeTruthy();
    expect(screen.queryByTestId("self-improvement-lesson-form")).toBeNull();
    expect(api.addLesson).toHaveBeenCalledExactlyOnceWith("proj-1", {
      text: "Deploy only in the morning",
      sourceRef: "manual",
    });
    expect(api.refresh).not.toHaveBeenCalled();
  });

  it("preserves the manual lesson input when saving fails", async () => {
    setup(
      { ...STATE, settings: { enabled: true, captureReviewLessons: true } },
      {
        addLesson: vi.fn(async () => {
          throw new ApiRequestError(409, "project_archived", "archived");
        }),
      },
    );
    fireEvent.click(await screen.findByTestId("self-improvement-lesson-add-toggle"));
    const input = screen.getByTestId("self-improvement-lesson-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "Keep this draft" } });
    fireEvent.click(screen.getByTestId("self-improvement-lesson-save"));
    expect((await screen.findByRole("alert")).textContent).toContain("This project is archived");
    expect(input.value).toBe("Keep this draft");
  });

  it("explains forgotten tombstones without clearing the draft", async () => {
    setup(
      { ...STATE, settings: { enabled: true, captureReviewLessons: true } },
      {
        addLesson: vi.fn(async () => ({
          id: "l-old",
          forgotten: true as const,
          relearned: false as const,
        })),
      },
    );
    fireEvent.click(await screen.findByTestId("self-improvement-lesson-add-toggle"));
    const input = screen.getByTestId("self-improvement-lesson-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "Previously forgotten" } });
    fireEvent.click(screen.getByTestId("self-improvement-lesson-save"));
    expect((await screen.findByTestId("self-improvement-lesson-forgotten")).textContent).toContain(
      "forgotten earlier",
    );
    expect(input.value).toBe("Previously forgotten");
  });

  it.each([
    [
      "capture off",
      { ...STATE, settings: { enabled: true, captureReviewLessons: false } },
      {},
      "Lesson collection is off",
    ],
    [
      "read-only",
      { ...STATE, settings: { enabled: true, captureReviewLessons: true } },
      { readOnly: true },
      "read-only",
    ],
    [
      "archived",
      { ...STATE, settings: { enabled: true, captureReviewLessons: true } },
      { archived: true },
      "This project is archived",
    ],
  ] as const)("blocks manual lesson add when %s", async (_label, first, props, reason) => {
    setup(first, {}, props);
    const notice = await screen.findByTestId("self-improvement-lesson-blocked");
    expect(notice.textContent).toContain(reason);
    const toggle = screen.getByTestId("self-improvement-lesson-add-toggle") as HTMLButtonElement;
    expect(toggle.disabled).toBe(true);
  });

  it("clears the draft when canceling and reopening the manual lesson editor", async () => {
    setup({ ...STATE, settings: { enabled: true, captureReviewLessons: true } });
    fireEvent.click(await screen.findByTestId("self-improvement-lesson-add-toggle"));
    const input = screen.getByTestId("self-improvement-lesson-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "Discard this draft" } });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByTestId("self-improvement-lesson-form")).toBeNull();
    fireEvent.click(screen.getByTestId("self-improvement-lesson-add-toggle"));
    expect((screen.getByTestId("self-improvement-lesson-input") as HTMLTextAreaElement).value).toBe(
      "",
    );
  });

  it("blocks saving lessons longer than 300 Unicode characters without truncating input", async () => {
    const api = setup({ ...STATE, settings: { enabled: true, captureReviewLessons: true } });
    fireEvent.click(await screen.findByTestId("self-improvement-lesson-add-toggle"));
    const input = screen.getByTestId("self-improvement-lesson-input") as HTMLTextAreaElement;
    const submit = screen.getByTestId("self-improvement-lesson-save") as HTMLButtonElement;
    fireEvent.change(input, { target: { value: "😀".repeat(300) } });
    expect(screen.getByTestId("self-improvement-lesson-count").textContent).toBe("300/300");
    expect(submit.disabled).toBe(false);
    expect(screen.queryByTestId("self-improvement-lesson-limit-error")).toBeNull();

    const tooLong = "😀".repeat(301);
    fireEvent.change(input, { target: { value: tooLong } });
    expect(input.value).toBe(tooLong);
    expect(screen.getByTestId("self-improvement-lesson-count").textContent).toBe("301/300");
    expect(screen.getByTestId("self-improvement-lesson-limit-error").textContent).toContain(
      "300 characters",
    );
    expect(submit.disabled).toBe(true);
    fireEvent.submit(submit.closest("form") as HTMLFormElement);
    expect(api.addLesson).not.toHaveBeenCalled();
  });

  it("disables the open manual lesson input when capture turns off", async () => {
    setup({ ...STATE, settings: { enabled: true, captureReviewLessons: true } });
    fireEvent.click(await screen.findByTestId("self-improvement-lesson-add-toggle"));
    const input = screen.getByTestId("self-improvement-lesson-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "Draft in progress" } });
    fireEvent.click(screen.getByRole("switch", { name: "Gather review lessons" }));
    await waitFor(() => expect(input.disabled).toBe(true));
    expect((screen.getByTestId("self-improvement-lesson-save") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(screen.getByTestId("self-improvement-lesson-blocked").textContent).toContain(
      "Lesson collection is off",
    );
    expect(input.value).toBe("Draft in progress");
  });

  it("isolates cache and late addLesson completion when switching hosts with same projectId", async () => {
    useConnectionStore.setState({ hostInstanceId: "host-a" });
    let resolveHostASave!: (value: {
      id: string;
      text: string;
      sourceRef: string;
      occurrenceCount: number;
      occurrenceCountLowerBound: boolean;
      lastSeenAt: string;
    }) => void;
    const hostAState: SelfImprovementState = {
      settings: { enabled: true, captureReviewLessons: true },
      proposals: [],
      lessons: [
        {
          id: "l-host-a",
          text: "Host A lesson only",
          sourceRef: "manual",
          occurrenceCount: 1,
          occurrenceCountLowerBound: false,
          lastSeenAt: "2026-12-29T00:00:00Z",
        },
      ],
    };
    const hostBState: SelfImprovementState = {
      settings: { enabled: true, captureReviewLessons: true },
      proposals: [],
      lessons: [
        {
          id: "l-host-b",
          text: "Host B lesson only",
          sourceRef: "manual",
          occurrenceCount: 1,
          occurrenceCountLowerBound: false,
          lastSeenAt: "2026-12-29T00:00:00Z",
        },
      ],
    };
    const client = createMockClient();
    const api = {
      get: vi.fn(async () =>
        useConnectionStore.getState().hostInstanceId === "host-a" ? hostAState : hostBState,
      ),
      refresh: vi.fn(async () => ({})),
      review: vi.fn(),
      dismiss: vi.fn(),
      exportDraft: vi.fn(),
      addLesson: vi.fn(
        () =>
          new Promise((resolve) => {
            resolveHostASave = resolve;
          }),
      ),
      forgetLesson: vi.fn(),
    };
    Object.assign(client, { selfImprovement: api });
    renderWithClient(<HostScopedSelfImprovement projectId="proj-1" />, client);

    expect(await screen.findByText("Host A lesson only")).toBeTruthy();
    fireEvent.click(screen.getByTestId("self-improvement-lesson-add-toggle"));
    fireEvent.change(screen.getByTestId("self-improvement-lesson-input"), {
      target: { value: "Host A draft" },
    });
    fireEvent.click(screen.getByTestId("self-improvement-lesson-save"));

    await act(async () => {
      useConnectionStore.setState({ hostInstanceId: "host-b" });
    });

    expect(await screen.findByText("Host B lesson only")).toBeTruthy();
    expect(screen.queryByText("Host A lesson only")).toBeNull();
    expect(screen.queryByText("Host A draft")).toBeNull();

    fireEvent.click(screen.getByTestId("self-improvement-lesson-add-toggle"));
    const hostBInput = screen.getByTestId("self-improvement-lesson-input") as HTMLTextAreaElement;
    fireEvent.change(hostBInput, { target: { value: "Host B draft" } });

    await act(async () => {
      resolveHostASave({
        id: "l-new-a",
        text: "Host A draft",
        sourceRef: "manual",
        occurrenceCount: 1,
        occurrenceCountLowerBound: false,
        lastSeenAt: "2026-12-29T00:01:00Z",
      });
    });

    expect(hostBInput.value).toBe("Host B draft");
    expect(screen.getByTestId("self-improvement-lesson-form")).toBeTruthy();
    expect(screen.queryByText("Host A draft")).toBeNull();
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
      [`${root}/refresh`, { mode: "retro" }],
      [`${root}/proposals/x/review`, { decision: "reject", confirmedDeviceClass: "J" }],
      ["PATCH", `${root}/proposals/x`, { status: "dismissed" }],
      ["DELETE", `${root}/lessons/l`, undefined],
    ]);
  });

  it("posts manual lessons and parses both saved and forgotten responses", async () => {
    const calls: unknown[][] = [];
    const saved = {
      id: "l-1",
      text: "Check tests first",
      sourceRef: "manual",
      occurrenceCount: 1,
      occurrenceCountLowerBound: false,
      lastSeenAt: "2026-12-29T00:00:00Z",
    };
    const api = httpSelfImprovementApi({
      post: (...args: unknown[]) => {
        calls.push(args.filter((arg) => typeof arg !== "function"));
        const parse = args.findLast((arg) => typeof arg === "function") as (v: unknown) => unknown;
        return Promise.resolve(parse({ lesson: saved }));
      },
    } as unknown as Fetcher);
    await expect(
      api.addLesson("p/1", { text: "Check tests first", sourceRef: "manual" }),
    ).resolves.toEqual(saved);
    expect(calls).toEqual([
      [
        "/projects/p%2F1/self-improvement/lessons",
        { text: "Check tests first", sourceRef: "manual" },
      ],
    ]);

    const tombstoneApi = httpSelfImprovementApi({
      post: (...args: unknown[]) => {
        const parse = args.findLast((arg) => typeof arg === "function") as (v: unknown) => unknown;
        return Promise.resolve(
          parse({ lesson: { id: "l-old", forgotten: true, relearned: false } }),
        );
      },
    } as unknown as Fetcher);
    await expect(tombstoneApi.addLesson("p/1", { text: "Old rule" })).resolves.toEqual({
      id: "l-old",
      forgotten: true,
      relearned: false,
    });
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
    [
      "general_project",
      "Code checks were skipped because this is a general project. You can still check records and documents.",
    ],
    [
      "mixed_scope_unenforceable",
      "Repository-wide code checks were skipped for this mixed project. Only tasks within the enforced code scope can run.",
    ],
    [
      "git_unavailable",
      "Code checks were skipped because a Git repository could not be verified. Initialize Git or connect a repository folder and try again.",
    ],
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

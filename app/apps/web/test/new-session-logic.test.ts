import {
  type ProviderCapabilities,
  type ProviderInfo,
  RECALL_MAX_EXCLUDED_MEMORY_IDS,
  type ReasoningEffort,
} from "@codeden/contracts";
import { beforeEach, describe, expect, it } from "vitest";
import {
  applyHeadroomProvider,
  buildHeadroomSelection,
  buildStartRequest,
  type DraftChoice,
  type DraftDefaults,
  emptyChoice,
  isHeadroomSelectionExpired,
  localConflict,
  normalizeHeadroomProvider,
  pickModel,
  resolveDraftChoice,
} from "@/lib/new-session";
import { hydrateComposerDrafts, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { getNewSessionDraft, useNewSessionStore } from "@/stores/new-session";

const caps = (over: Partial<ProviderCapabilities> = {}): ProviderCapabilities => ({
  resume: true,
  steer: true,
  interrupt: true,
  approvals: true,
  userQuestions: true,
  subagents: true,
  rollback: false,
  fork: true,
  images: true,
  planMode: false,
  reasoningEffort: false,
  mcp: true,
  skills: true,
  ...over,
});

const planner: ProviderInfo = {
  id: "planner",
  displayName: "Planner",
  capabilities: caps({ planMode: true, reasoningEffort: true }),
  models: [
    { id: "small", label: "Small", efforts: [] },
    { id: "big", label: "Big", efforts: ["low", "high"], isDefault: true },
  ],
};
const plain: ProviderInfo = {
  id: "plain",
  displayName: "Plain",
  capabilities: caps(),
  models: [{ id: "only", label: "Only", efforts: [] }],
};

type ProjectDefaults = NonNullable<DraftDefaults["project"]>;
const noProjectDefaults: ProjectDefaults = {
  defaultProvider: null,
  defaultModel: null,
  defaultEffort: null,
  autonomy: null,
};
const projectWith = (over: Partial<ProjectDefaults>): ProjectDefaults => ({
  ...noProjectDefaults,
  ...over,
});
const agentOn = (
  provider: string,
  model: string | null = null,
  effort: ReasoningEffort | null = null,
) => ({
  provider,
  model,
  effort,
});

const defaults = (over: Partial<DraftDefaults> = {}): DraftDefaults => ({
  providers: [planner, plain],
  project: noProjectDefaults,
  agent: agentOn("auto"),
  defaultAutonomy: "auto",
  ...over,
});
const choice = (over: Partial<DraftChoice> = {}): DraftChoice => ({ ...emptyChoice, ...over });

describe("resolveDraftChoice (the New session draft's defaults)", () => {
  it("never applies a default model or effort on a provider it wasn't set for (#261)", () => {
    const pick = (d: DraftDefaults, c = choice()) => {
      const { provider, model, effort } = resolveDraftChoice(c, d);
      return { provider: provider?.id, model, effort };
    };
    // Settings names Planner's model, but the project defaults to Plain.
    const settingsSmall = agentOn("planner", "small", "high");
    const projectPlain = projectWith({ defaultProvider: "plain" });
    expect(pick(defaults({ project: projectPlain, agent: settingsSmall }))).toEqual({
      provider: "plain",
      model: "only",
      effort: null,
    });
    // The draft switched provider: neither the project's nor Settings' model follows it.
    const projectSmall = projectWith({
      defaultProvider: "planner",
      defaultModel: "small",
      defaultEffort: "high",
    });
    expect(
      pick(
        defaults({ project: projectSmall, agent: settingsSmall }),
        choice({ provider: "plain" }),
      ),
    ).toEqual({ provider: "plain", model: "only", effort: null });
    // Settings' provider isn't installed: its model isn't used on the first ready provider.
    expect(pick(defaults({ agent: agentOn("gone", "x", "high") }))).toEqual({
      provider: "planner",
      model: "big",
      effort: null,
    });
    // Effort is dropped on a provider without reasoning effort.
    expect(pick(defaults({ agent: agentOn("plain", "only", "high") }))).toEqual({
      provider: "plain",
      model: "only",
      effort: null,
    });
  });

  it("takes the autonomy picked, else the project's, else the Settings default", () => {
    const autonomy = (c: DraftChoice, d: DraftDefaults) => resolveDraftChoice(c, d).autonomy;
    expect(autonomy(choice(), defaults({ defaultAutonomy: "supervised" }))).toBe("supervised");
    const project = projectWith({ autonomy: "full" });
    expect(autonomy(choice(), defaults({ project }))).toBe("full");
    expect(autonomy(choice({ autonomy: "read_only" }), defaults({ project }))).toBe("read_only");
  });
});

describe("buildStartRequest", () => {
  const input = { text: "Add a README section" };

  it("clears prior provider accountId, model, and effort when applying headroom or switching provider", () => {
    const prior = choice({
      provider: "planner",
      accountId: "acc-planner-1",
      model: "small",
      effort: "high",
      planMode: true,
    });
    const switched = applyHeadroomProvider(prior, "plain", "planner");
    expect(switched.provider).toBe("plain");
    expect(switched.accountId).toBeNull();
    expect(switched.model).toBeNull();
    expect(switched.effort).toBeNull();
    expect(switched.planMode).toBe(true);

    const sameProviderApplied = applyHeadroomProvider(prior, "planner", "planner");
    expect(sameProviderApplied.provider).toBe("planner");
    expect(sameProviderApplied.accountId).toBeNull();
    expect(sameProviderApplied.model).toBe("small");
    expect(sameProviderApplied.effort).toBe("high");

    const pickedOther = pickModel(prior, {
      provider: "plain",
      model: "only",
      effort: null,
    });
    expect(pickedOther.provider).toBe("plain");
    expect(pickedOther.accountId).toBeUndefined();

    const headroomSelection = buildHeadroomSelection({
      state: "recommended",
      evaluatedAt: "2026-12-22T10:00:00.000Z",
      recommendedProvider: "plain",
      candidates: [
        {
          provider: "plain",
          eligibility: "eligible",
          reason: null,
          limitingWindowId: "weekly",
          limitingRemainingPercent: 70,
          limitingResetsAt: "2026-12-25T18:00:00.000Z",
          limitingUsedPercentAt: "2026-12-22T09:59:45.000Z",
          earliestResetsAt: "2026-12-25T18:00:00.000Z",
          authGeneration: 2,
          validity: "fresh",
        },
        {
          provider: "planner",
          eligibility: "eligible",
          reason: null,
          limitingWindowId: "5h",
          limitingRemainingPercent: 25,
          limitingResetsAt: "2026-12-22T15:00:00.000Z",
          limitingUsedPercentAt: "2026-12-22T09:59:45.000Z",
          earliestResetsAt: "2026-12-22T15:00:00.000Z",
          authGeneration: 1,
          validity: "fresh",
        },
      ],
    });
    expect(headroomSelection).toEqual({
      provider: "plain",
      limitingWindowId: "weekly",
      limitingUsedPercentAt: "2026-12-22T09:59:45.000Z",
      authGeneration: 2,
      evaluatedAt: "2026-12-22T10:00:00.000Z",
    });
    expect(
      buildHeadroomSelection({
        state: "tie",
        evaluatedAt: "2026-12-22T10:00:00.000Z",
        recommendedProvider: null,
        candidates: [],
      }),
    ).toBeNull();

    const resolvedPlain = resolveDraftChoice(switched, defaults());
    const reqMatched = buildStartRequest(
      "p1",
      input,
      resolvedPlain,
      "",
      null,
      null,
      undefined,
      headroomSelection,
    );
    expect(reqMatched.provider).toBe("plain");
    expect(reqMatched.accountId).toBeUndefined();
    expect(reqMatched.headroomSelection).toEqual(headroomSelection);

    const resolvedPlanner = resolveDraftChoice(choice({ provider: "planner" }), defaults());
    const reqMismatched = buildStartRequest(
      "p1",
      input,
      resolvedPlanner,
      "",
      null,
      null,
      undefined,
      headroomSelection,
    );
    expect(reqMismatched.headroomSelection).toBeUndefined();

    const reqWithWorkKey = buildStartRequest(
      "p1",
      input,
      resolvedPlain,
      "issue:2417",
      null,
      null,
      undefined,
      headroomSelection,
    );
    expect(reqWithWorkKey.workKey).toBe("issue:2417");
    expect(reqWithWorkKey.headroomSelection).toBeUndefined();

    const evaluatedMs = Date.parse("2026-12-22T10:00:00.000Z");
    if (!headroomSelection) {
      throw new Error("expected headroomSelection");
    }
    const descriptors = [
      { id: "agy", aliases: ["antigravity"], minUsageIntervalSecs: 300 },
      { id: "future-provider-x", aliases: ["future-alias"], minUsageIntervalSecs: 180 },
    ];
    expect(normalizeHeadroomProvider("antigravity", descriptors)).toBe("agy");
    expect(normalizeHeadroomProvider("future-alias", descriptors)).toBe("future-provider-x");
    expect(isHeadroomSelectionExpired(headroomSelection, evaluatedMs + 59_000, descriptors)).toBe(
      false,
    );
    expect(isHeadroomSelectionExpired(headroomSelection, evaluatedMs + 61_000, descriptors)).toBe(
      true,
    );
    expect(
      isHeadroomSelectionExpired(
        { ...headroomSelection, provider: "antigravity" },
        evaluatedMs + 299_000,
        descriptors,
      ),
    ).toBe(false);
    expect(
      isHeadroomSelectionExpired(
        { ...headroomSelection, provider: "antigravity" },
        evaluatedMs + 301_000,
        descriptors,
      ),
    ).toBe(true);
    expect(
      isHeadroomSelectionExpired(
        { ...headroomSelection, provider: "future-alias" },
        evaluatedMs + 179_000,
        descriptors,
      ),
    ).toBe(false);
    expect(
      isHeadroomSelectionExpired(
        { ...headroomSelection, provider: "future-alias" },
        evaluatedMs + 181_000,
        descriptors,
      ),
    ).toBe(true);

    const aliasReq = buildStartRequest(
      "p1",
      input,
      {
        ...resolvedPlain,
        provider: { ...plain, id: "future-provider-x" },
      },
      "",
      null,
      null,
      undefined,
      { ...headroomSelection, provider: "future-alias" },
      descriptors,
    );
    expect(aliasReq.headroomSelection).toEqual({ ...headroomSelection, provider: "future-alias" });

    const store = useNewSessionStore.getState();
    store.setChoice("p-switch", {
      provider: "planner",
      accountId: "acc-1",
      model: "small",
      effort: "high",
    });
    store.setChoice("p-switch", applyHeadroomProvider(prior, "planner", "planner"));
    expect(useNewSessionStore.getState().drafts["p-switch"]?.choice).toMatchObject({
      provider: "planner",
      model: "small",
      effort: "high",
    });
    expect(useNewSessionStore.getState().drafts["p-switch"]?.choice.accountId).toBeUndefined();

    store.setChoice("p-implicit", {
      provider: null,
      accountId: "acc-1",
      model: "small",
      effort: "high",
    });
    store.setChoice(
      "p-implicit",
      applyHeadroomProvider(
        getNewSessionDraft(useNewSessionStore.getState(), "p-implicit").choice,
        "planner",
        "planner",
      ),
    );
    expect(useNewSessionStore.getState().drafts["p-implicit"]?.choice).toMatchObject({
      provider: "planner",
      model: "small",
      effort: "high",
    });
    expect(useNewSessionStore.getState().drafts["p-implicit"]?.choice.accountId).toBeUndefined();

    store.setChoice("p-switch", { provider: "plain" });
    expect(useNewSessionStore.getState().drafts["p-switch"]?.choice).toMatchObject({
      provider: "plain",
      model: null,
      effort: null,
    });
    expect(useNewSessionStore.getState().drafts["p-switch"]?.choice.accountId).toBeUndefined();
  });

  it("turns an unpersisted conflict into a record the conflict card can retry", () => {
    const request = buildStartRequest(
      "p1",
      { text: "Fix the login bug\nmore detail" },
      resolveDraftChoice(choice(), defaults()),
      "",
    );
    const existing = [
      {
        kind: "session" as const,
        id: "s1",
        sessionId: "s1",
        projectId: "p1",
        startedBy: { kind: "user" as const },
        purpose: "Fix login",
        workKey: "request:fix-login",
        scope: { projectId: "p1" },
        progress: null,
        status: "running" as const,
        startedAt: "2026-11-12T10:00:00.000Z",
      },
    ];
    const record = localConflict(
      request,
      { status: "conflict", existing },
      new Date("2026-11-12T11:00:00.000Z"),
    );
    expect(record).toMatchObject({
      id: `local:${Date.parse("2026-11-12T11:00:00.000Z")}`,
      projectId: "p1",
      request: { purpose: "Fix the login bug", workKey: "request:fix-login" },
      start: request,
      status: "open",
    });
  });
});

describe("New session draft persistence", () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    useConnectionStore.setState({
      auth: "ok",
      draftScope: {
        origin: "http://localhost:4317",
        hostEnvironmentId: "local",
        accountScope: null,
        deviceId: null,
      },
    });
    useComposerStore.setState({ drafts: {} });
    useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
  });

  it("restores new and follow-up drafts including attachments for a verified session", () => {
    const image = {
      id: "a1",
      type: "image" as const,
      name: "shot.png",
      mediaType: "image/png" as const,
      data: "AAAA",
      previewUrl: "data:image/png;base64,AAAA",
    };
    const store = useComposerStore.getState();
    store.setText(newSessionDraftKey("p1"), "Write the docs");
    store.addAttachments(newSessionDraftKey("p1"), [image]);
    store.addAttachments(newSessionDraftKey("p2"), [image]);
    store.setText("session-1", "A follow-up");
    useComposerStore.setState({ drafts: {} });
    hydrateComposerDrafts();
    expect(useComposerStore.getState().drafts).toEqual({
      [newSessionDraftKey("p1")]: {
        text: "Write the docs[Image #1]",
        segments: [
          { kind: "text", text: "Write the docs" },
          { kind: "chip", id: "a1" },
        ],
        attachments: [image],
      },
      [newSessionDraftKey("p2")]: {
        text: "[Image #1]",
        segments: [{ kind: "chip", id: "a1" }],
        attachments: [image],
      },
      "session-1": { text: "A follow-up", attachments: [] },
    });
  });

  it("restores the options and work key from the browser, not the first messages", () => {
    const store = useNewSessionStore.getState();
    store.setChoice("p1", { provider: "plain", planMode: true, serviceTier: "fast" });
    store.setWorkKey("p1", "issue:7");
    const held = {
      materialRef: {
        id: "mat-1",
        projectId: "p1",
        sha256: "a".repeat(64),
        kind: "document" as const,
        relPath: "docs/plan.md",
        title: "plan",
      },
      quoteRefs: [
        {
          sessionId: "s-past",
          itemId: "i-past",
          contentRevision: 1,
          contentSha256: "b".repeat(64),
        },
      ],
      excludedMemoryIds: Array.from(
        { length: RECALL_MAX_EXCLUDED_MEMORY_IDS },
        (_, i) => `mem-${i}`,
      ).sort(),
    };
    store.setMaterialRef("p1", held.materialRef);
    for (const ref of held.quoteRefs) store.addQuoteRef("p1", ref);
    store.setExcludedMemoryIds("p1", held.excludedMemoryIds);
    store.setExcludedMemoryIds("p1", [...held.excludedMemoryIds, "one-too-many"]);
    store.setFirstMessage("s1", { text: "hello" });
    expect(localStorage.getItem("codeden.new-session")).toBeNull();
    const saved = JSON.parse(sessionStorage.getItem("agentflow.session-drafts") ?? "{}");
    expect(saved).not.toHaveProperty("firstMessages");
    const drafts = {
      p1: {
        choice: { ...emptyChoice, provider: "plain", planMode: true, serviceTier: "fast" },
        workKey: "issue:7",
        ...held,
      },
    };
    expect(saved.newSessions).toEqual(drafts);
    useNewSessionStore.setState(useNewSessionStore.getInitialState());
    sessionStorage.setItem("agentflow.session-drafts", JSON.stringify(saved));
    hydrateComposerDrafts();
    expect(useNewSessionStore.getState().drafts).toEqual(drafts);
    store.reset("p1");
    expect(useNewSessionStore.getState().drafts).toEqual({});
  });
});

import { describe, expect, it } from "vitest";
import {
  Capabilities,
  CapabilityUnavailableError,
  capabilityState,
  defaultSettings,
  Snapshot,
} from "../src";
import { CapabilityId } from "../src/capabilities";

const baseSnapshot = {
  seq: 0,
  serverVersion: "0.0.0",
  generatedAt: "2026-12-05T00:00:00.000Z",
  settings: defaultSettings(),
  projects: [],
  sessions: [],
  inbox: [],
  automations: [],
  runner: {
    state: "disconnected",
    runnerId: null,
    version: null,
    providers: [],
    lastError: null,
    responsive: false,
  },
};

describe("capability contract", () => {
  it("round-trips the snapshot capabilities field", () => {
    const capabilities = {
      schema: 1,
      items: {
        "agent_config.diff": { state: "available" },
        "agent_config.hooks_skills_write": { state: "unavailable", reason: "disabled" },
        "github.pr_merge": { state: "unavailable", reason: "not_built" },
        "bots.computer_control": { state: "available" },
        "qa.ios_simulator_input": { state: "available" },
        "qa.ios_simulator_advanced": { state: "unavailable", reason: "unsupported_platform" },
      },
    };
    const parsed = Snapshot.parse(JSON.parse(JSON.stringify({ ...baseSnapshot, capabilities })));
    expect(parsed.capabilities).toEqual(capabilities);
    expect(capabilityState(parsed.capabilities, "bots.computer_control")).toEqual({
      state: "available",
    });
    expect(capabilityState(parsed.capabilities, "qa.ios_simulator_input")).toEqual({
      state: "available",
    });
    expect(capabilityState(parsed.capabilities, "qa.ios_simulator_advanced")).toEqual({
      state: "unavailable",
      reason: "unsupported_platform",
    });
    expect(capabilityState(parsed.capabilities, "github.pr_merge")).toEqual({
      state: "unavailable",
      reason: "not_built",
    });
    expect(capabilityState(parsed.capabilities, "providers.agy_read_only")).toEqual({
      state: "unavailable",
      reason: "not_built",
    });
    expect(capabilityState(parsed.capabilities, "agent_config.diff")).toEqual({
      state: "available",
    });
    expect(capabilityState(parsed.capabilities, "agent_config.hooks_skills_write")).toEqual({
      state: "unavailable",
      reason: "disabled",
    });
  });

  it("treats a missing id, a missing field and an unknown schema as unavailable", () => {
    const closed = { state: "unavailable", reason: "not_built" };
    const known = Capabilities.parse({ schema: 1, items: {} });
    expect(capabilityState(known, "voice.speech")).toEqual(closed);
    expect(capabilityState(undefined, "voice.speech")).toEqual(closed);
    for (const id of [
      "oncall.repro_mobile_lease",
      "bots.workflow_handoff_steps",
      "bots.workflow_triggers_skills",
      "bots.routine_run_once_on_wake",
      "automations.extended_guards",
      "af.stage_models",
      "af.parallel_review",
      "af.effort_max",
      "sessions.pr_feedback",
      "settings.utility_model",
      "channels.webhook_bot_wake",
      "af.unverified_start_models",
      "sessions.conversation_quote",
      "sessions.approved_recall",
      "sessions.delete",
      "sessions.pm_work_tasks",
      "sessions.limit_resume_policy",
      "sessions.limit_reset_notify",
      "lsp.manager",
      "lsp.bridge",
      "agent_config.hooks_skills_write",
      "providers.anthropic_messages",
      "providers.openai_responses",
      "providers.google_generate_content",
      "qa.ios_simulator_advanced",
    ] as const) {
      expect(capabilityState(known, id)).toEqual(closed);
      expect(capabilityState(undefined, id)).toEqual(closed);
    }
    const generalOnly = Capabilities.parse({
      schema: 1,
      items: { "oncall.repro": { state: "available" } },
    });
    expect(capabilityState(generalOnly, "oncall.repro_mobile_lease")).toEqual(closed);
    const future = Capabilities.parse({
      schema: 2,
      items: { "voice.speech": { state: "available" } },
    });
    expect(capabilityState(future, "voice.speech")).toEqual(closed);
  });

  it.each(["login", "", null])("reads a provider whose sign-in command is %j", (loginCommand) => {
    const provider = { id: "local-llm", displayName: "Local LLM", loginCommand };
    const parsed = Snapshot.parse({ ...baseSnapshot, providers: [provider] });
    expect(parsed.providers).toEqual([provider]);
  });

  it("does not let an unreadable capabilities value break the snapshot", () => {
    const parsed = Snapshot.parse({ ...baseSnapshot, capabilities: { schema: "x" } });
    expect(parsed.capabilities).toBeUndefined();
    const odd = Capabilities.parse({
      schema: 1,
      items: { "voice.speech": { state: "sleeping" } },
    });
    expect(capabilityState(odd, "voice.speech")).toEqual({
      state: "unavailable",
      reason: "not_built",
    });
  });

  it("decodes skills.sync as registered, available, disabled, missing or unknown schema", () => {
    const closed = { state: "unavailable", reason: "not_built" };
    expect(CapabilityId.parse("skills.sync")).toBe("skills.sync");
    expect(CapabilityId.options.filter((id) => id === "skills.sync")).toHaveLength(1);

    const wire = (items: Record<string, unknown>) =>
      JSON.parse(JSON.stringify({ ...baseSnapshot, capabilities: { schema: 1, items } }));

    const on = Snapshot.parse(wire({ "skills.sync": { state: "available" } }));
    expect(capabilityState(on.capabilities, "skills.sync")).toEqual({ state: "available" });

    const disabledItem = { state: "unavailable", reason: "disabled" };
    const off = Snapshot.parse(wire({ "skills.sync": disabledItem }));
    expect(off.capabilities).toEqual({ schema: 1, items: { "skills.sync": disabledItem } });
    expect(capabilityState(off.capabilities, "skills.sync")).toEqual(disabledItem);

    const odd = Snapshot.parse(wire({ "skills.sync": { state: "syncing" } }));
    expect(capabilityState(odd.capabilities, "skills.sync")).toEqual(closed);

    const missing = Capabilities.parse({ schema: 1, items: {} });
    expect(capabilityState(missing, "skills.sync")).toEqual(closed);
    expect(capabilityState(undefined, "skills.sync")).toEqual(closed);

    const future = Capabilities.parse({
      schema: 2,
      items: { "skills.sync": { state: "available" } },
    });
    expect(capabilityState(future, "skills.sync")).toEqual(closed);
  });

  it("parses the rejection envelope and refuses reasons outside the closed set", () => {
    const body = {
      error: {
        code: "capability_unavailable",
        message: "This feature is not available in this build.",
        capability: "github.pr_merge",
        reason: "not_built",
      },
    };
    expect(CapabilityUnavailableError.parse(JSON.parse(JSON.stringify(body)))).toEqual(body);
    expect(
      CapabilityUnavailableError.safeParse({ error: { ...body.error, reason: "later" } }).success,
    ).toBe(false);
    expect(
      CapabilityUnavailableError.safeParse({ error: { code: "not_found", message: "Not found" } })
        .success,
    ).toBe(false);
  });

  it("handles af.incident_publish membership and state transitions", async () => {
    const id = "af.incident_publish" as const;
    const { CapabilityId } = await import("../src/capabilities");
    expect(CapabilityId.parse(id)).toBe(id);
    expect(CapabilityId.options).toContain(id);
    const closed = { state: "unavailable", reason: "not_built" };
    const missing = Capabilities.parse({ schema: 1, items: {} });
    expect(capabilityState(missing, id)).toEqual(closed);
    expect(capabilityState(undefined, id)).toEqual(closed);
    const disabled = Capabilities.parse({
      schema: 1,
      items: { "af.incident_publish": { state: "unavailable", reason: "disabled" } },
    });
    expect(capabilityState(disabled, id)).toEqual({ state: "unavailable", reason: "disabled" });
    const available = Capabilities.parse({
      schema: 1,
      items: { "af.incident_publish": { state: "available" } },
    });
    expect(capabilityState(available, id)).toEqual({ state: "available" });
    const future = Capabilities.parse({
      schema: 2,
      items: { "af.incident_publish": { state: "available" } },
    });
    expect(capabilityState(future, id)).toEqual(closed);
  });

  it("keeps §28 closed reasons unchanged and fails closed for §50 opt-in capability ids", async () => {
    const { CapabilityUnavailableReason } = await import("../src/capabilities");
    expect(CapabilityUnavailableReason.options).toEqual([
      "not_built",
      "unsupported_platform",
      "missing_dependency",
      "disabled",
    ]);
    const closed = { state: "unavailable", reason: "not_built" };
    const empty = Capabilities.parse({ schema: 1, items: {} });
    for (const id of [
      "bots.memory_restore_review",
      "personal_assist.device_query",
      "providers.multi_account_login",
      "sessions.limit_resume_policy",
      "sessions.limit_reset_notify",
    ] as const) {
      expect(capabilityState(empty, id)).toEqual(closed);
      expect(capabilityState(undefined, id)).toEqual(closed);
    }
  });

  it("decodes sessions.limit_resume_policy and sessions.limit_reset_notify states", () => {
    const closed = { state: "unavailable", reason: "not_built" };
    for (const id of ["sessions.limit_resume_policy", "sessions.limit_reset_notify"] as const) {
      expect(CapabilityId.parse(id)).toBe(id);
      expect(CapabilityId.options.filter((item) => item === id)).toHaveLength(1);
      const available = Capabilities.parse({ schema: 1, items: { [id]: { state: "available" } } });
      expect(capabilityState(available, id)).toEqual({ state: "available" });
      const disabled = Capabilities.parse({
        schema: 1,
        items: { [id]: { state: "unavailable", reason: "disabled" } },
      });
      expect(capabilityState(disabled, id)).toEqual({ state: "unavailable", reason: "disabled" });
      const future = Capabilities.parse({ schema: 2, items: { [id]: { state: "available" } } });
      expect(capabilityState(future, id)).toEqual(closed);
    }
  });
});

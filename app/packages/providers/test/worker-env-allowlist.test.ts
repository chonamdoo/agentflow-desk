import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { claudeEnv } from "../src/claude/options";
import { openCodeServerEnv } from "../src/opencode/server";
import { agentEnv } from "../src/util/agent-env";

const INJECTED_KEYS = [
  "AWS_SECRET_ACCESS_KEY",
  "GITHUB_TOKEN",
  "CUSTOM_API_KEY",
  "DB_PASSWORD",
  "UNRELATED_FOO",
  "DBUS_SESSION_BUS_ADDRESS",
  "CODEDEN_HOME",
  "ELECTRON_RUN_AS_NODE",
  "LANG",
  "AGENT_FLOW_CARD_ID",
  "AF_RUN_ID",
] as const;

const saved = new Map<string, string | undefined>();
const dirs: string[] = [];

function setProcessEnv(vars: Record<string, string | undefined>): void {
  for (const key of INJECTED_KEYS) {
    if (!saved.has(key)) saved.set(key, process.env[key]);
  }
  for (const [key, value] of Object.entries(vars)) {
    if (!saved.has(key)) saved.set(key, process.env[key]);
    if (value === undefined) delete process.env[key];
    else process.env[key] = value;
  }
}

afterEach(() => {
  for (const [key, value] of saved) {
    if (value === undefined) delete process.env[key];
    else process.env[key] = value;
  }
  saved.clear();
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

describe("worker env allowlist", () => {
  it("strips host secrets and unlisted variables from agentEnv, claudeEnv, and openCodeServerEnv", () => {
    setProcessEnv({
      AWS_SECRET_ACCESS_KEY: "aws-secret-value",
      GITHUB_TOKEN: "ghp-secret-value",
      CUSTOM_API_KEY: "custom-api-key-value",
      DB_PASSWORD: "db-password-value",
      UNRELATED_FOO: "unrelated-bar",
      DBUS_SESSION_BUS_ADDRESS: "unix:path=/tmp/dbus-bus",
      CODEDEN_HOME: "/tmp/codeden-secret-home",
      ELECTRON_RUN_AS_NODE: "1",
      LANG: "en_US.UTF-8",
      AGENT_FLOW_CARD_ID: "card-42",
      AF_RUN_ID: "run-99",
    });

    const env = agentEnv();
    for (const forbidden of [
      "AWS_SECRET_ACCESS_KEY",
      "GITHUB_TOKEN",
      "CUSTOM_API_KEY",
      "DB_PASSWORD",
      "UNRELATED_FOO",
      "DBUS_SESSION_BUS_ADDRESS",
      "CODEDEN_HOME",
      "ELECTRON_RUN_AS_NODE",
    ]) {
      expect(env).not.toHaveProperty(forbidden);
    }
    expect(env.PATH).toBe(process.env.PATH);
    expect(env.HOME).toBe(process.env.HOME);
    expect(env.LANG).toBe("en_US.UTF-8");
    expect(env.AGENT_FLOW_CARD_ID).toBe("card-42");
    expect(env.AF_RUN_ID).toBe("run-99");

    const claude = claudeEnv({ CI: "true" });
    expect(claude).not.toHaveProperty("AWS_SECRET_ACCESS_KEY");
    expect(claude).not.toHaveProperty("GITHUB_TOKEN");
    expect(claude).not.toHaveProperty("CUSTOM_API_KEY");
    expect(claude).not.toHaveProperty("DB_PASSWORD");
    expect(claude).not.toHaveProperty("UNRELATED_FOO");
    expect(claude.AGENT_FLOW_CARD_ID).toBe("card-42");

    const opencode = openCodeServerEnv(process.env, {}, "pw", {});
    expect(opencode).not.toHaveProperty("AWS_SECRET_ACCESS_KEY");
    expect(opencode).not.toHaveProperty("GITHUB_TOKEN");
    expect(opencode).not.toHaveProperty("CUSTOM_API_KEY");
    expect(opencode).not.toHaveProperty("DB_PASSWORD");
    expect(opencode).not.toHaveProperty("UNRELATED_FOO");
    expect(opencode.AGENT_FLOW_CARD_ID).toBe("card-42");
  });

  it("blocks secret suffixes even on otherwise allowed prefixes", () => {
    const out = agentEnv(
      {},
      {
        PATH: "/usr/bin",
        HOME: "/home/u",
        AGENT_FLOW_SECRET_KEY: "bad",
        AF_API_TOKEN: "bad",
        XDG_SESSION_TOKEN: "bad",
        AF_HUMAN_SURFACE: "1",
        AF_HOST_SESSION: "1",
        AF_TEST_DISABLE: "guard",
        AF_CGROUP_ROOT: "/sys/fs/cgroup",
        AGENT_FLOW_STATE_ROOT: "/tmp/af-state",
        AF_RUN: "r1",
        AGENT_FLOW_CARD_ID: "ok",
      },
    );
    expect(out).toEqual({
      PATH: "/usr/bin",
      HOME: "/home/u",
      AGENT_FLOW_STATE_ROOT: "/tmp/af-state",
      AF_RUN: "r1",
      AGENT_FLOW_CARD_ID: "ok",
    });
  });

  it("keeps temp dir clean on test helper", () => {
    const d = mkdtempSync(join(tmpdir(), "env-test-"));
    dirs.push(d);
    expect(agentEnv({}, { PATH: "/bin", HOME: d, TMPDIR: d })).toEqual({
      PATH: "/bin",
      HOME: d,
      TMPDIR: d,
    });
  });
});

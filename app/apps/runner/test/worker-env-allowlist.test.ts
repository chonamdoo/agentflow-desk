import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { childEnv } from "../src/process/env";
import { ProcessSupervisor } from "../src/process/supervisor";
import { CheckRunner } from "../src/workspace/checks";

const saved = new Map<string, string | undefined>();
const dirs: string[] = [];

function setVars(vars: Record<string, string | undefined>): void {
  for (const [k, v] of Object.entries(vars)) {
    if (!saved.has(k)) saved.set(k, process.env[k]);
    if (v === undefined) delete process.env[k];
    else process.env[k] = v;
  }
}

afterEach(() => {
  for (const [k, v] of saved) {
    if (v === undefined) delete process.env[k];
    else process.env[k] = v;
  }
  saved.clear();
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

describe("runner worker env allowlist", () => {
  it("strips host secrets and unlisted vars in childEnv and CheckRunner", async () => {
    const dir = mkdtempSync(join(tmpdir(), "runner-env-allowlist-"));
    dirs.push(dir);
    setVars({
      AWS_SECRET_ACCESS_KEY: "aws-secret",
      GITHUB_TOKEN: "ghp-token",
      CUSTOM_API_KEY: "custom-key",
      DB_PASSWORD: "db-password",
      UNRELATED_FOO: "foo-bar",
      DBUS_SESSION_BUS_ADDRESS: "unix:path=/tmp/dbus",
      AF_HUMAN_SURFACE: "1",
      AF_HOST_SESSION: "1",
      AF_TEST_DISABLE: "guard",
      AGENT_FLOW_STATE_ROOT: "/tmp/af-state",
      LANG: "en_US.UTF-8",
      AGENT_FLOW_CARD_ID: "card-7",
    });

    const child = childEnv({ CI: "true" });
    expect(child).not.toHaveProperty("AWS_SECRET_ACCESS_KEY");
    expect(child).not.toHaveProperty("GITHUB_TOKEN");
    expect(child).not.toHaveProperty("CUSTOM_API_KEY");
    expect(child).not.toHaveProperty("DB_PASSWORD");
    expect(child).not.toHaveProperty("UNRELATED_FOO");
    expect(child).not.toHaveProperty("DBUS_SESSION_BUS_ADDRESS");
    expect(child).not.toHaveProperty("AF_HUMAN_SURFACE");
    expect(child).not.toHaveProperty("AF_HOST_SESSION");
    expect(child).not.toHaveProperty("AF_TEST_DISABLE");
    expect(child.AGENT_FLOW_STATE_ROOT).toBe("/tmp/af-state");
    expect(child.AGENT_FLOW_CARD_ID).toBe("card-7");
    expect(child.LANG).toBe("en_US.UTF-8");

    const checks = new CheckRunner(new ProcessSupervisor(), {});
    const res = await checks.run({
      name: "check.run",
      sessionId: "s1",
      cwd: dir,
      timeoutMs: 30_000,
      command:
        'node -e "console.log(JSON.stringify({aws:process.env.AWS_SECRET_ACCESS_KEY??null,gh:process.env.GITHUB_TOKEN??null,api:process.env.CUSTOM_API_KEY??null,pw:process.env.DB_PASSWORD??null,foo:process.env.UNRELATED_FOO??null,dbus:process.env.DBUS_SESSION_BUS_ADDRESS??null,human:process.env.AF_HUMAN_SURFACE??null,host:process.env.AF_HOST_SESSION??null,testDisable:process.env.AF_TEST_DISABLE??null,stateRoot:process.env.AGENT_FLOW_STATE_ROOT??null,card:process.env.AGENT_FLOW_CARD_ID??null,lang:process.env.LANG??null,hasPath:Boolean(process.env.PATH)}))"',
    });
    expect(res.exitCode).toBe(0);
    expect(JSON.parse(res.output.trim())).toEqual({
      aws: null,
      gh: null,
      api: null,
      pw: null,
      foo: null,
      dbus: null,
      human: null,
      host: null,
      testDisable: null,
      stateRoot: "/tmp/af-state",
      card: "card-7",
      lang: "en_US.UTF-8",
      hasPath: true,
    });
  });
});

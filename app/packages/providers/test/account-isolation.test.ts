import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { classifyAcpError, failedPrompt } from "../src/acp/errors";
import { ClaudeAdapter } from "../src/claude/adapter";
import { CodexAdapter } from "../src/codex/adapter";
import { touchesCodedenCredentials } from "../src/policy/codeden-home";
import { isProviderLoginFile, touchesProviderLogin } from "../src/policy/provider-logins";
import { classifyCommand, classifyRead, type RiskContext } from "../src/policy/risk";

const temps: string[] = [];

function tempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "codeden-acct-iso-"));
  temps.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of temps.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("multi-account provider detection isolation and security guards", () => {
  it("detects two concurrent Claude accounts in isolated CLAUDE_CONFIG_DIRs without cross-talk", async () => {
    const dir = tempDir();
    const fakeClaude = join(dir, "fake-claude.mjs");
    writeFileSync(
      fakeClaude,
      `#!/usr/bin/env node
import { readFileSync } from "node:fs";
import { join } from "node:path";
const args = process.argv.slice(2);
if (args.includes("--version")) {
  console.log("2.1.300 (Claude Code)");
  process.exit(0);
}
if (args[0] === "auth" && args[1] === "status") {
  const cfg = process.env.CLAUDE_CONFIG_DIR;
  if (!cfg) {
    console.log(JSON.stringify({ loggedIn: false }));
    process.exit(1);
  }
  try {
    const raw = JSON.parse(readFileSync(join(cfg, "fake-auth.json"), "utf8"));
    console.log(JSON.stringify(raw));
    process.exit(raw.loggedIn ? 0 : 1);
  } catch {
    console.log(JSON.stringify({ loggedIn: false }));
    process.exit(1);
  }
}
process.exit(1);
`,
      { mode: 0o755 },
    );
    chmodSync(fakeClaude, 0o755);

    const personalDir = join(dir, "personal");
    const workDir = join(dir, "work");
    const unauthDir = join(dir, "unauth");
    mkdirSync(personalDir, { recursive: true });
    mkdirSync(workDir, { recursive: true });
    mkdirSync(unauthDir, { recursive: true });
    writeFileSync(
      join(personalDir, "fake-auth.json"),
      JSON.stringify({ loggedIn: true, authMethod: "claude.ai", email: "personal@example.com" }),
    );
    writeFileSync(
      join(workDir, "fake-auth.json"),
      JSON.stringify({ loggedIn: true, authMethod: "claude.ai", email: "work@example.com" }),
    );

    const adapter = new ClaudeAdapter({
      executable: { kind: "node-script", path: fakeClaude, script: fakeClaude },
    });

    const [sPersonal, sWork, sUnauth] = await Promise.all([
      adapter.detect({ env: { CLAUDE_CONFIG_DIR: personalDir } }),
      adapter.detect({ env: { CLAUDE_CONFIG_DIR: workDir } }),
      adapter.detect({ env: { CLAUDE_CONFIG_DIR: unauthDir } }),
    ]);

    expect(sPersonal.loggedIn).toBe(true);
    expect(sPersonal.account).toBe("personal@example.com");
    expect(sWork.loggedIn).toBe(true);
    expect(sWork.account).toBe("work@example.com");
    expect(sUnauth.loggedIn).toBe(false);
    expect(process.env.CLAUDE_CONFIG_DIR).toBeUndefined();
  });

  it("detects two concurrent Codex accounts in isolated CODEX_HOMEs", async () => {
    const dir = tempDir();
    const fakeCodex = join(dir, "fake-codex.mjs");
    writeFileSync(
      fakeCodex,
      `#!/usr/bin/env node
import { readFileSync } from "node:fs";
import { join } from "node:path";
const args = process.argv.slice(2);
if (args.includes("--version")) {
  console.log("codex-cli 0.170.0");
  process.exit(0);
}
if (args[0] === "login" && args[1] === "status") {
  const home = process.env.CODEX_HOME;
  try {
    const mode = readFileSync(join(home, "mode.txt"), "utf8").trim();
    console.log(mode);
    process.exit(0);
  } catch {
    console.log("Not logged in");
    process.exit(1);
  }
}
process.exit(1);
`,
      { mode: 0o755 },
    );
    chmodSync(fakeCodex, 0o755);

    const codexA = join(dir, "codex-a");
    const codexB = join(dir, "codex-b");
    mkdirSync(codexA, { recursive: true });
    mkdirSync(codexB, { recursive: true });
    writeFileSync(join(codexA, "mode.txt"), "Logged in using ChatGPT");

    const adapter = new CodexAdapter({
      executable: { kind: "node-script", path: fakeCodex, script: fakeCodex },
    });

    const [a, b] = await Promise.all([
      adapter.detect({ env: { CODEX_HOME: codexA } }),
      adapter.detect({ env: { CODEX_HOME: codexB } }),
    ]);
    expect(a.loggedIn).toBe(true);
    expect(a.authMethod).toBe("chatgpt");
    expect(b.loggedIn).toBe(false);
  });

  it("separates transient 429 from usage_limit and extracts retryAt in ACP error classification", () => {
    expect(classifyAcpError(new Error("HTTP 429 rate limit exceeded, try again shortly"))).toBe(
      "transient",
    );
    expect(classifyAcpError(new Error("Too many requests right now"))).toBe("transient");

    const limitErr = new Error("Monthly usage limit reached; resets at 2026-11-27T09:00:00Z");
    expect(classifyAcpError(limitErr)).toBe("usage_limit");
    const outcome = failedPrompt(limitErr, "Antigravity");
    expect(outcome.type).toBe("failed");
    if (outcome.type === "failed") {
      expect(outcome.kind).toBe("usage_limit");
      expect(outcome.retryAt).toBe("2026-11-27T09:00:00.000Z");
    }
  });

  it("blocks cross-account provider-profiles/** and AGY_HOME reads even at full autonomy", () => {
    const posix: RiskContext = {
      cwd: "/home/me/.codeden/wt/repo/sess-a",
      platform: "linux",
      home: "/home/me",
      tempRoots: ["/tmp"],
      codedenHome: "/home/me/.codeden",
      env: { AGY_HOME: "/custom/agy-profile" },
    };

    expect(
      touchesCodedenCredentials("/home/me/.codeden/provider-profiles/acct_b/auth.json", posix),
    ).toBe(true);
    expect(
      touchesCodedenCredentials("~/.codeden/provider-profiles/*/credentials.json", posix),
    ).toBe(true);
    expect(
      touchesProviderLogin("/home/me/.codeden/provider-profiles/acct_b/credentials.json", posix),
    ).toBe(true);
    expect(isProviderLoginFile("/custom/agy-profile/oauth_creds.json", "/home/me", posix.env)).toBe(
      true,
    );

    const readVerdict = classifyRead("/home/me/.codeden/provider-profiles/acct_b/auth.json", posix);
    expect(readVerdict).toMatchObject({ risky: true, action: "secrets" });

    const cmdVerdict = classifyCommand("cat /custom/agy-profile/credentials.json", posix);
    expect(cmdVerdict).toMatchObject({ risky: true, action: "secrets" });
  });
});

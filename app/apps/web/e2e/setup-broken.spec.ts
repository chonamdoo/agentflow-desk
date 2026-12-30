import { mkdirSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { SetupCheck } from "@codeden/contracts";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const win = process.platform === "win32";
let server: E2eServer;
let fakeBin = "";

function writeBrokenProviders(bin: string): void {
  mkdirSync(bin, { recursive: true });
  if (win) {
    writeFileSync(
      join(bin, "claude.cmd"),
      '@ECHO off\r\nSETLOCAL\r\nSET dp0=%~dp0\r\n"%dp0%\\node.exe"  "%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js" %*\r\n',
    );
    writeFileSync(
      join(bin, "claude.ps1"),
      '$basedir=Split-Path $MyInvocation.MyCommand.Definition -Parent\n& "node$exe"  "$basedir/node_modules/@anthropic-ai/claude-code/cli.js" $args\n',
    );
    return;
  }
  symlinkSync("../lib/node_modules/@anthropic-ai/claude-code/cli.js", join(bin, "claude"));
  writeFileSync(join(bin, "codex"), "#!/bin/sh\necho codex-cli 0.160.0\n", { mode: 0o644 });
}

function limitedPath(bin: string): string {
  if (!win) return [bin, "/usr/bin", "/bin"].join(":");
  const root = process.env.SystemRoot ?? "C:\\Windows";
  return [
    bin,
    join(root, "System32"),
    root,
    join(root, "System32", "WindowsPowerShell", "v1.0"),
  ].join(";");
}

async function setupStatus(page: Page): Promise<SetupCheck[]> {
  const res = await page.request.get(`${server.url}/api/setup/status`, {
    headers: { authorization: `Bearer ${server.token}` },
  });
  expect(res.status()).toBe(200);
  return ((await res.json()) as { checks: SetupCheck[] }).checks;
}

test.describe("setup with a broken provider install (§31)", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      builtin: true,
      pinPath: true,
      env: (base, env) => {
        fakeBin = join(base, "fake-bin");
        writeBrokenProviders(fakeBin);
        const out: NodeJS.ProcessEnv = {};
        for (const [key, value] of Object.entries(env)) {
          if (key.toLowerCase() !== "path") out[key] = value;
        }
        return {
          ...out,
          PATH: limitedPath(fakeBin),
          AFDESK_ISOLATED_BIN_DIR: fakeBin,
          AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
        };
      },
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("names the broken copies with reinstall guidance instead of a login error", async ({
    page,
  }) => {
    const shim = join(fakeBin, win ? "claude.cmd" : "claude");
    const reason = win ? "없는 패키지 파일을 가리킵니다" : "없는 파일을 가리킵니다";
    const code = win ? "shim_target_missing" : "dangling_link";

    const checks = await setupStatus(page);
    const claudeBody = checks.find((c) => c.id === "claude");
    expect(claudeBody).toMatchObject({
      state: "error",
      installed: false,
      executablePath: null,
      loggedIn: null,
      version: null,
      fix: { kind: "install" },
    });
    expect(claudeBody?.detail).toBeUndefined();
    expect(claudeBody?.broken?.[0]).toMatchObject({ path: shim, code, reason });
    expect(claudeBody?.broken?.[0]?.target).toContain(
      join("@anthropic-ai", "claude-code", "cli.js"),
    );
    const agyBody = checks.find((c) => c.id === "agy");
    expect(agyBody).toMatchObject({ state: "missing", installed: false });
    expect(agyBody?.broken).toBeUndefined();

    await page.goto(server.launchUrl);
    await expect(page).toHaveURL(/\/setup$/);
    const checklist = page.getByTestId("setup-checklist");
    await expect(checklist.getByText("확인 중…")).toHaveCount(0, { timeout: 60_000 });
    const row = checklist.locator("[data-check=claude]");
    await expect(row).toHaveAttribute("data-state", "error");
    await expect(row.getByTestId("setup-tool-status")).toHaveText("깨진 설치");
    await expect(row.getByRole("button")).toHaveCount(1);
    await row.getByRole("button", { name: "Claude Code 다시 설치", exact: true }).click();
    const panel = checklist.getByTestId("setup-tool-panel");
    await expect(panel).toContainText(`Claude Code가 설치되어 있지만 깨졌습니다: \`${shim}\``);
    await expect(panel).toContainText(reason);
    await expect(panel).toContainText("다시 설치하거나 남은 shim을 지우세요");
    await expect(panel).not.toContainText(/login state|로그인 상태/i);
    await expect(panel.getByRole("button", { name: "명령 복사" })).toBeVisible();
    await expect(panel.getByRole("button", { name: "터미널에서 열기" })).toBeVisible();

    const details = panel.getByTestId("check-details");
    await expect(details.getByTestId("check-broken-guide")).toContainText(
      "남은 shim을 직접 지우세요",
    );
    const first = details.getByTestId("check-broken-list").locator("li").first();
    await expect(first).toHaveAttribute("data-code", code);
    await expect(first).toContainText(shim);
    await expect(first).toContainText(reason);
    await expect(first).toContainText(join("@anthropic-ai", "claude-code", "cli.js"));
    if (win) await expect(details).toContainText(join(fakeBin, "claude.ps1"));

    const agyRow = checklist.locator("[data-check=agy]");
    await expect(agyRow).toHaveAttribute("data-state", "missing");
    await expect(agyRow.getByTestId("setup-tool-status")).toHaveText("미설치");

    if (win) return;
    const copy = join(fakeBin, "codex");
    expect(checks.find((c) => c.id === "codex")).toMatchObject({
      state: "error",
      installed: false,
      fix: { kind: "install" },
      broken: [{ path: copy, code: "not_executable", reason: "실행 권한이 없습니다" }],
    });
    expect(checks.find((c) => c.id === "codex")?.broken?.[0]).not.toHaveProperty("target");
    const codexRow = checklist.locator("[data-check=codex]");
    await expect(codexRow.getByTestId("setup-tool-status")).toHaveText("깨진 설치");
    await codexRow.getByTestId("setup-tool-toggle").click();
    await expect(panel).toHaveCount(1);
    await expect(panel).toContainText(
      `Codex가 설치되어 있지만 깨졌습니다: \`${copy}\` 실행 권한이 없습니다`,
    );
    const item = panel.getByTestId("check-broken-list").locator("li").first();
    await expect(item).toHaveAttribute("data-code", "not_executable");
    await expect(item).toContainText("실행 권한 없음");
    await expect(item).toContainText(copy);
  });
});

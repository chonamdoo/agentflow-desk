import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

function makeExecutable(filePath: string, body: string) {
  writeFileSync(filePath, body, "utf8");
  chmodSync(filePath, 0o755);
}

test("Web CodeIntelPanel shows TypeScript 6 guide for TS 7.0.2-only projects and stays ready for TS 6.0.3 projects against real af-desk-server (#1885)", async ({
  page,
}) => {
  const server = await startE2eServer({
    env: (base, env) => {
      const globalPrefix = join(base, "global-ts-node");
      const globalBin = join(globalPrefix, "bin");
      const tsLspDir = join(globalPrefix, "lib", "node_modules", "typescript-language-server");
      const globalTsDir = join(globalPrefix, "lib", "node_modules", "typescript");
      mkdirSync(globalBin, { recursive: true });
      mkdirSync(join(tsLspDir, "lib"), { recursive: true });
      mkdirSync(join(globalTsDir, "lib"), { recursive: true });

      makeExecutable(join(globalBin, "node"), "#!/bin/sh\necho v24.14.1\n");
      writeFileSync(
        join(tsLspDir, "package.json"),
        JSON.stringify({ name: "typescript-language-server", version: "6.0.2" }),
      );
      const cliPath = join(tsLspDir, "lib", "cli.mjs");
      makeExecutable(cliPath, "#!/bin/sh\necho 6.0.2\n");
      symlinkSync(cliPath, join(globalBin, "typescript-language-server"));
      writeFileSync(
        join(globalTsDir, "package.json"),
        JSON.stringify({ name: "typescript", version: "7.0.2" }),
      );

      return {
        ...env,
        PATH: `${globalBin}:${env.PATH ?? ""}`,
      };
    },
  });

  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = `${server.url}/api`;
    expect((await page.request.post(`${api}/setup/complete`, { headers, data: {} })).ok()).toBe(
      true,
    );
    expect(
      (
        await page.request.patch(`${api}/settings`, {
          headers,
          data: { appearance: { theme: "dark", language: "ko" }, lsp: { enabled: true } },
        })
      ).ok(),
    ).toBe(true);

    mkdirSync(join(server.repo, "src"), { recursive: true });
    writeFileSync(join(server.repo, ".gitignore"), "node_modules/\n");
    writeFileSync(join(server.repo, "src", "app.ts"), "export const answer: number = 42;\n");
    execFileSync("git", ["add", "."], { cwd: server.repo, stdio: "ignore" });
    execFileSync("git", ["commit", "-q", "-m", "ts fixture"], {
      cwd: server.repo,
      stdio: "ignore",
    });

    const projRes = await page.request.post(`${api}/projects`, {
      headers,
      data: { source: { type: "local", path: server.repo } },
    });
    expect(projRes.ok()).toBe(true);
    const { project } = (await projRes.json()) as { project: { id: string } };

    const sessRes = await page.request.post(`${api}/sessions`, {
      headers,
      data: {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: "LS TS 7.0.2 check",
        workKey: `task:ts702-${Date.now()}`,
      },
    });
    expect(sessRes.ok()).toBe(true);
    const sessJson = (await sessRes.json()) as {
      session?: { id: string; cwd?: string };
      sessionId?: string;
    };
    const sessionId = sessJson.session?.id ?? sessJson.sessionId ?? "";
    const worktreeRoot = sessJson.session?.cwd ?? server.repo;
    expect(sessionId).not.toBe("");

    const tsDir = join(worktreeRoot, "node_modules", "typescript");
    mkdirSync(join(tsDir, "lib"), { recursive: true });
    writeFileSync(
      join(tsDir, "package.json"),
      JSON.stringify({ name: "typescript", version: "7.0.2" }),
    );

    const sessionLaunchUrl = new URL(server.launchUrl);
    sessionLaunchUrl.pathname = `/sessions/${encodeURIComponent(sessionId)}`;
    await page.setViewportSize({ width: 1280, height: 860 });
    await page.goto(sessionLaunchUrl.toString(), { waitUntil: "domcontentloaded" });

    await page.keyboard.press("Alt+2");
    const filesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
    await expect(filesTab).toBeVisible({ timeout: 15_000 });
    await filesTab.click();

    const search = page.getByRole("textbox", { name: "파일 찾기" });
    await expect(search).toBeVisible({ timeout: 15_000 });
    await search.fill("src/app.ts");
    await page.getByTestId("files-tree").getByRole("button", { name: "app.ts" }).first().click();

    const toggle = page.getByRole("button", { name: "코드 분석" });
    await expect(toggle).toBeVisible({ timeout: 15_000 });
    await toggle.click();

    const region = page.getByRole("region", { name: "코드 분석" });
    const card = region.getByRole("group", { name: "typescript-language-server 설치 안내" });
    await expect(card).toBeVisible({ timeout: 15_000 });
    await expect(card.getByText("호환되지 않는 버전")).toBeVisible();
    await expect(
      card.getByText(/감지된 TypeScript 7\.0\.2에 tsserver\.js가 없습니다/),
    ).toBeVisible();
    await expect(card.getByText(/typescript@6\.0\.3/)).toBeVisible();
    await expect(region.getByRole("button", { name: "진단 실행" })).toHaveCount(0);

    const overflowDark = await card.evaluate((el) => ({
      scrollWidth: el.scrollWidth,
      clientWidth: el.clientWidth,
    }));
    expect(overflowDark.scrollWidth).toBeLessThanOrEqual(overflowDark.clientWidth + 1);

    await card.getByRole("button", { name: "다시 확인" }).click();
    await expect(card).toBeVisible({ timeout: 15_000 });
    await expect(card.getByText("호환되지 않는 버전")).toBeVisible();

    expect(
      (
        await page.request.patch(`${api}/settings`, {
          headers,
          data: { appearance: { theme: "light", language: "ko" }, lsp: { enabled: true } },
        })
      ).ok(),
    ).toBe(true);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.keyboard.press("Alt+2");
    const filesTabLight = page.getByRole("tab", { name: "폴더", exact: true }).first();
    await expect(filesTabLight).toBeVisible({ timeout: 15_000 });
    await filesTabLight.click();
    const searchLight = page.getByRole("textbox", { name: "파일 찾기" });
    await expect(searchLight).toBeVisible({ timeout: 15_000 });
    await searchLight.fill("src/app.ts");
    await page.getByTestId("files-tree").getByRole("button", { name: "app.ts" }).first().click();
    const toggleLight = page.getByRole("button", { name: "코드 분석" });
    await expect(toggleLight).toBeVisible({ timeout: 15_000 });
    await toggleLight.click();
    await expect(card).toBeVisible({ timeout: 15_000 });
    const overflowLight = await card.evaluate((el) => ({
      scrollWidth: el.scrollWidth,
      clientWidth: el.clientWidth,
    }));
    expect(overflowLight.scrollWidth).toBeLessThanOrEqual(overflowLight.clientWidth + 1);

    writeFileSync(
      join(tsDir, "package.json"),
      JSON.stringify({ name: "typescript", version: "6.0.3" }),
    );
    writeFileSync(join(tsDir, "lib", "tsserver.js"), "module.exports = {};\n");

    await card.getByRole("button", { name: "다시 확인" }).click();
    await expect(card).toHaveCount(0, { timeout: 15_000 });
    await expect(region.getByRole("button", { name: "진단 실행" })).toBeVisible({
      timeout: 15_000,
    });
  } finally {
    await server.stop();
  }
});

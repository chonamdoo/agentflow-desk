import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const FAKE_LSP_SERVER = `
let buf = Buffer.alloc(0);
function send(obj) {
  const body = Buffer.from(JSON.stringify(obj), "utf8");
  process.stdout.write("Content-Length: " + body.length + "\\r\\n\\r\\n");
  process.stdout.write(body);
}
function handle(msg) {
  const { id, method } = msg;
  if (method === "initialize") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        capabilities: {
          positionEncoding: "utf-16",
          definitionProvider: false,
          referencesProvider: false,
          documentSymbolProvider: false,
          diagnosticProvider: false,
          textDocumentSync: 1
        }
      }
    });
  } else if (method === "shutdown") {
    send({ jsonrpc: "2.0", id, result: null });
  } else if (method === "exit") {
    process.exit(0);
  } else if (id !== undefined) {
    send({ jsonrpc: "2.0", id, result: null });
  }
}
process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const headerEnd = buf.indexOf("\\r\\n\\r\\n");
    if (headerEnd === -1) break;
    const header = buf.subarray(0, headerEnd).toString("utf8");
    const match = /Content-Length:\\s*(\\d+)/i.exec(header);
    if (!match) break;
    const len = Number.parseInt(match[1], 10);
    const total = headerEnd + 4 + len;
    if (buf.length < total) break;
    const body = buf.subarray(headerEnd + 4, total).toString("utf8");
    buf = buf.subarray(total);
    handle(JSON.parse(body));
  }
});
`;

test("CodeIntelPanel renders unsupported notice for document_symbols when server reports supported=false (#1014)", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, env) => {
      const toolDir = join(base, "lsp-tools");
      mkdirSync(toolDir, { recursive: true });
      const lspScript = join(toolDir, "fake-lsp.cjs");
      writeFileSync(lspScript, FAKE_LSP_SERVER, "utf8");
      const raPath = join(toolDir, "rust-analyzer");
      writeFileSync(
        raPath,
        `#!/bin/sh\nif [ "$1" = "--version" ]; then echo "rust-analyzer 1.94.1"; exit 0; fi\nexec "${process.execPath}" "${lspScript}" "$@"\n`,
        "utf8",
      );
      chmodSync(raPath, 0o755);
      return {
        ...env,
        PATH: `${toolDir}${delimiter}${env.PATH ?? ""}`,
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
    writeFileSync(
      join(server.repo, "Cargo.toml"),
      '[package]\nname = "symdemo"\nversion = "0.1.0"\nedition = "2021"\n',
    );
    writeFileSync(join(server.repo, "src", "main.rs"), "fn main() {}\n");
    execFileSync("git", ["add", "."], { cwd: server.repo, stdio: "ignore" });
    execFileSync("git", ["commit", "-q", "-m", "rust fixture"], {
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
        purpose: "LS document_symbols unsupported check",
        workKey: `task:ls-sym-${Date.now()}`,
      },
    });
    expect(sessRes.ok()).toBe(true);
    const sessJson = (await sessRes.json()) as {
      session?: { id: string };
      sessionId?: string;
    };
    const sessionId = sessJson.session?.id ?? sessJson.sessionId ?? "";
    expect(sessionId).not.toBe("");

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
    await search.fill("src/main.rs");
    await page.getByTestId("files-tree").getByRole("button", { name: "main.rs" }).first().click();

    const toggle = page.getByRole("button", { name: "코드 분석", exact: true });
    await expect(toggle).toBeVisible({ timeout: 15_000 });
    await toggle.click();

    const region = page.getByRole("region", { name: "코드 분석" });
    await expect(region.getByRole("tab", { name: "이동" })).toBeVisible({ timeout: 15_000 });
    await region.getByRole("tab", { name: "이동" }).click();

    const responsePromise = page.waitForResponse((res) => res.url().endsWith("/api/lsp/query"));
    await region.getByRole("button", { name: "기호 목록" }).click();
    const reply = (await (await responsePromise).json()) as {
      operation: string;
      supported: boolean;
      symbols: unknown[];
    };
    expect(reply).toMatchObject({
      operation: "document_symbols",
      supported: false,
      symbols: [],
    });

    await expect(
      region.getByText("이 언어 서버는 기호 목록을 지원하지 않아 결과가 불완전합니다."),
    ).toBeVisible({ timeout: 15_000 });
    await expect(region.getByText("결과 없음")).toHaveCount(0);
    await expect(region.getByRole("list", { name: "기호 목록" })).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

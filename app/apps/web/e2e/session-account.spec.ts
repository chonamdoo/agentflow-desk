import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

function providerBin(base: string, provider: string, log: string) {
  const script = join(base, "account-probe.mjs");
  const home =
    provider === "claude" ? "CLAUDE_CONFIG_DIR" : provider === "codex" ? "CODEX_HOME" : "AGY_HOME";
  writeFileSync(
    script,
    `
import { appendFileSync } from "node:fs";
import { basename } from "node:path";
import { createInterface } from "node:readline";
const id = basename(process.env[${JSON.stringify(home)}] ?? "unbound");
const record = () => appendFileSync(${JSON.stringify(log)}, id + "\\n");
const out = (value) => console.log(JSON.stringify(value));
const limited = id.endsWith("-1");
const text = "confirmed-" + id;
const error = "You've hit your limit · resets 2099-01-01T00:00:00Z";
if (${JSON.stringify(provider)} === "agy") {
  for await (const line of createInterface({input:process.stdin})) {
    const {method,id:rid} = JSON.parse(line);
    const rpc = {jsonrpc:"2.0", id:rid};
    const reply = result => out({...rpc,result});
    if (method === "initialize") reply({protocolVersion:1});
    else if (method === "session/new") reply({sessionId:id,modes:{availableModes:[{id:"default"},{id:"plan"}]},configOptions:[]});
    else if (method === "session/set_mode") reply({modeId:"plan"});
    else if (method === "session/prompt") {
      record();
      if(limited) out({...rpc,error:{code:-32000,message:"RESOURCE_EXHAUSTED: " + error}});
      else {
        out({jsonrpc:"2.0",method:"session/update",params:{sessionId:id,update:{sessionUpdate:"agent_message_chunk",content:{type:"text",text}}}});
        reply({stopReason:"end_turn"});
      }
    } else if (method === "session/close") { reply({}); break; }
    else if (rid !== undefined) reply({});
  }
} else if (process.argv.includes("exec")) {
  record();
  if (limited) { console.error("HTTP 429 Too Many Requests · resets 2099-01-01T00:00:00Z"); process.exitCode = 1; }
  else {
    out({type:"thread.started",thread_id:id});
    out({type:"item.completed",item:{id:"m1",type:"agent_message",text}});
    out({type:"turn.completed",usage:{input_tokens:1,output_tokens:1}});
  }
} else if (process.argv.includes("--print") || process.argv.includes("-p")) {
  record();
  out(limited ? {type:"result",is_error:true,result:error} : {type:"result",subtype:"success",session_id:id,result:text});
}
`,
  );
  const bin = join(base, "account-probe");
  const cmd = [process.execPath, script].map((x) => `'${x.replaceAll("'", "'\\''")}'`).join(" ");
  writeFileSync(bin, `#!/bin/sh\nexec ${cmd} "$@"\n`, { mode: 0o755 });
  return bin;
}

for (const provider of ["claude", "codex", "agy"]) {
  test(`${provider} explicit profile change is persisted before sending, automatic failover stays off`, async ({
    page,
  }, testInfo) => {
    const log = testInfo.outputPath("profiles.txt");
    writeFileSync(log, "");
    const calls = () => readFileSync(log, "utf8").trim().split("\n");
    const server = await startE2eServer({
      env: (base, env) => ({ ...env, AFDESK_TEST_PROVIDER_BIN: providerBin(base, provider, log) }),
    });
    try {
      const api = async (method: string, path: string, data?: unknown) => {
        const response = await page.request.fetch(`${server.url}/api${path}`, {
          method,
          headers: { authorization: `Bearer ${server.token}` },
          data,
        });
        expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
        return response.json();
      };
      await page.goto(server.launchUrl);
      await api("POST", "/setup/complete", {});
      const { project } = await api("POST", "/projects", {
        source: { type: "local", path: server.repo },
      });
      const first = `qa-${provider}-1`,
        second = `qa-${provider}-2`,
        third = `qa-${provider}-3`;
      for (const id of [first, second, third]) {
        await api("POST", "/provider-accounts", {
          id,
          label: id,
          providerKind: provider,
          authMode: "subscription_cli",
          profileIsolation: "isolated_dir",
          profileDir: `profiles/${id}`,
          enabled: true,
        });
      }
      const policy = { autoSwitchOnLimit: false, backupAccountIds: [second, third] };
      await api("PATCH", "/settings", { providers: { accountFailover: { [provider]: policy } } });
      const before = (await api("GET", "/settings")).providers.accountFailover;
      expect(before[provider]).toMatchObject(policy);
      const other = await api("POST", "/sessions", {
        projectId: project.id,
        provider,
        accountId: second,
        role: "agent",
        purpose: "Control session",
      });
      const { sessionId } = await api("POST", "/sessions", {
        projectId: project.id,
        provider,
        accountId: first,
        role: "agent",
        purpose: "Explicit profile",
      });
      const path = `/sessions/${sessionId}`;
      const detail = () => api("GET", path);
      await api("POST", `${path}/messages`, { text: "limit check" });
      await expect.poll(async () => (await detail()).turns.at(-1)?.status).toBe("failed");
      expect((await detail()).session.accountId).toBe(first);
      expect(calls()).toEqual([first]);
      await api("POST", `${path}/switch-account`, { accountId: second });
      const { code } = await api("POST", "/network/mobile-pair", {
        scope: "mobile:readonly",
        allowLoopback: true,
      });
      const { sessionToken, scope, boundHost } = await api("POST", "/auth/pair/exchange", {
        code,
        deviceName: "Read only",
        scope: "mobile:readonly",
      });
      expect(scope).toBe("mobile:readonly");
      expect(typeof sessionToken).toBe("string");
      expect(boundHost).toBe(`127.0.0.1:${new URL(server.url).port}`);
      const restricted = () =>
        fetch(`http://${boundHost}/api${path}/switch-account`, {
          method: "POST",
          headers: { authorization: `Bearer ${sessionToken}`, "content-type": "application/json" },
          body: JSON.stringify({ accountId: third }),
        });
      expect((await restricted()).status).toBe(403);
      expect((await detail()).session.accountId).toBe(second);
      await api("DELETE", "/network/devices");
      expect((await restricted()).status).toBe(401);
      expect((await detail()).session.accountId).toBe(second);
      await page.goto(`${server.url}${path}`);
      const trigger = page.getByRole("button", { name: /Provider and model:/ });
      const select = page.getByLabel("프로바이더 계정 선택");
      await trigger.click();
      await expect(select).toHaveValue(second);
      const url = `${server.url}/api${path}/switch-account`;
      const denied = page.waitForResponse(url);
      await select.selectOption(first);
      expect((await denied).status()).toBe(400);
      await expect(select).toBeEnabled();
      await expect(select).toHaveValue(second);
      expect((await detail()).session.accountId).toBe(second);
      await page.context().setOffline(true);
      try {
        const disconnected = page.waitForEvent("requestfailed", (req) => req.url() === url);
        await select.selectOption(third);
        await disconnected;
        await expect(select).toBeDisabled();
        await expect(select).toHaveValue(second);
        await page.keyboard.press("Escape");
      } finally {
        await page.context().setOffline(false);
      }
      const confirm = page.getByRole("button", { name: "계정 다시 확인" });
      await confirm.click();
      await expect(confirm).toHaveCount(0);
      await trigger.click();
      await expect(select).toBeEnabled();
      await expect(select).toHaveValue(second);
      const input = page.locator("textarea:visible").last();
      const send = page.getByRole("button", { name: /^(전송|Send)$/ });
      let sent = 0;
      page.on("request", (req) => {
        if (req.method() === "POST" && req.url() === `${server.url}/api${path}/messages`) sent++;
      });
      const cdp = await page.context().newCDPSession(page);
      const throttle = (latency: number) =>
        cdp.send("Network.emulateNetworkConditions", {
          offline: false,
          latency,
          downloadThroughput: -1,
          uploadThroughput: -1,
        });
      await cdp.send("Network.enable");
      await cdp.send("Network.setBlockedURLs", { urls: [`${server.url}/api/sessions?ids=*`] });
      try {
        const committed = page.waitForResponse(url);
        await select.selectOption(third);
        expect((await committed).status()).toBe(200);
        await expect(select).toHaveValue(third);
        await expect(select).toBeDisabled();
        await page.keyboard.press("Escape");
        await input.fill("verify first");
        await input.press("Enter");
        await expect(input).toHaveValue("verify first");
        await confirm.click();
        await expect(confirm).toBeEnabled();
        await expect(send).toBeDisabled();
        expect(sent).toBe(0);
      } finally {
        await cdp.send("Network.setBlockedURLs", { urls: [] });
      }
      await api("POST", `${path}/switch-account`, { accountId: second });
      await confirm.click();
      await expect(confirm).toHaveCount(0);
      await trigger.click();
      await expect(select).toHaveValue(second);
      await throttle(2200);
      await select.selectOption(third);
      try {
        await expect.poll(async () => (await detail()).session.accountId).toBe(third);
        await page.keyboard.press("Escape");
        await input.fill("keep draft");
        await input.press("Enter");
        await expect(input).toHaveValue("keep draft");
        await expect(send).toBeDisabled();
        await api("POST", `${path}/switch-account`, { accountId: second });
      } finally {
        await throttle(0);
      }
      await expect(send).toBeEnabled();
      expect(sent).toBe(0);
      await trigger.click();
      await expect(select).toHaveValue(second);
      const switched = page.waitForResponse(url);
      await select.selectOption(third);
      expect((await switched).request().postDataJSON()).toEqual({ accountId: third });
      await expect(select).toHaveValue(third);
      await expect.poll(async () => (await detail()).session.accountId).toBe(third);
      await page.reload();
      await trigger.click();
      await expect(select).toHaveValue(third);
      await page.screenshot({ path: testInfo.outputPath("confirmed.png"), animations: "disabled" });
      await page.keyboard.press("Escape");
      expect(calls()).toEqual([first]);
      await throttle(2200);
      await input.fill("follow up");
      await input.press("Enter");
      try {
        await expect.poll(() => sent).toBe(1);
        await trigger.click();
        await expect(select).toBeDisabled();
        await page.keyboard.press("Escape");
      } finally {
        await throttle(0);
        await cdp.detach();
      }
      await expect(page.getByText(`confirmed-${third}`, { exact: true }).first()).toBeVisible();
      expect((await detail()).session.accountId).toBe(third);
      expect(calls()).toEqual([first, third]);
      expect((await api("GET", `/sessions/${other.sessionId}`)).session.accountId).toBe(second);
      expect((await api("GET", "/settings")).providers.accountFailover).toEqual(before);
    } finally {
      await server.stop();
    }
  });
}

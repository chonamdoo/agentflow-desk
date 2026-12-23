import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { assertNoStandaloneBotComposerContext } from "./support/composer-context-check";
import { type E2eServer, startE2eServer } from "./support/server";

const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

async function api<T>(
  server: E2eServer,
  page: Page,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

const startSizes = [
  { width: 1280, height: 800, label: "1280" },
  { width: 390, height: 844, label: "390" },
  { width: 360, height: 740, label: "360x740" },
  { width: 360, height: 800, label: "360" },
];

async function visibleBox(item: Locator) {
  await expect(item).toBeVisible();
  await expect(item).toBeInViewport({ ratio: 1 });
  const box = await item.evaluate((el) => {
    const { left, right, top, bottom, width, height } = el.getBoundingClientRect();
    const center = document.elementFromPoint((left + right) / 2, (top + bottom) / 2);
    return { left, right, top, bottom, width, height, covered: !el.contains(center) };
  });
  expect(box.covered, `${item} is covered`).toBe(false);
  return box;
}

async function readableBox(item: Locator) {
  const box = await visibleBox(item);
  const overflow = await item.evaluate((el) => ({
    horizontal: el.scrollWidth - el.clientWidth,
    vertical: el.scrollHeight - el.clientHeight,
  }));
  expect(overflow, `${item} clips its contents`).toEqual({ horizontal: 0, vertical: 0 });
  return box;
}

async function touchBox(button: Locator) {
  const box = await readableBox(button);
  expect(box.width, `${button} width`).toBeGreaterThanOrEqual(44);
  expect(box.height, `${button} height`).toBeGreaterThanOrEqual(44);
  return box;
}

async function expectHomeTargetAboveComposer(page: Page) {
  const box = page.locator("fieldset.message-box");
  const tools = box.locator(".message-tools");
  const picker = page.getByTestId("home-project-target-picker");
  const select = page.getByTestId("home-project-target-select");
  await expect(tools.getByTestId("home-project-target-picker")).toHaveCount(0);
  await expect(box.getByTestId("home-project-target-picker")).toHaveCount(0);
  const frame = await visibleBox(box);
  const pickerBox = await readableBox(picker);
  const selectBox = await touchBox(select);
  expect(pickerBox.bottom).toBeLessThanOrEqual(frame.top);
  expect(pickerBox.left).toBeGreaterThanOrEqual(frame.left);
  expect(pickerBox.right).toBeLessThanOrEqual(frame.right);
  expect(selectBox.bottom).toBeLessThanOrEqual(frame.top);
  if ((await picker.getAttribute("data-selected")) === "true") {
    const clearBox = await touchBox(page.getByTestId("home-project-target-clear"));
    expect(clearBox.bottom).toBeLessThanOrEqual(frame.top);
    expect(clearBox.left).toBeGreaterThanOrEqual(selectBox.right);
    expect(clearBox.right).toBeLessThanOrEqual(frame.right);
  }
  return { frame, pickerBox, selectBox };
}

async function openConversation(page: Page, url: string, sessionId: string) {
  const [response] = await Promise.all([
    page.waitForResponse((res) => {
      const endpoint = new URL(res.url());
      return (
        endpoint.origin === new URL(url).origin &&
        endpoint.pathname === `/api/usage/sessions/${sessionId}`
      );
    }),
    page.goto(url),
  ]);
  expect(response.status()).toBe(200);
  expect(await response.json()).toMatchObject({ sessionId });
  const isRoom = sessionId.startsWith("room:");
  const form = page.getByTestId(isRoom ? "room-composer-form" : "bot-run-form");
  const toolsTrigger = page.getByTestId(isRoom ? "room-attach-btn" : "bot-attach-btn");
  await expect(toolsTrigger).toHaveAttribute("aria-haspopup", "menu");
  await expect(toolsTrigger).toHaveAttribute("aria-label", /^(Input tools|입력 도구)$/);
  await assertNoStandaloneBotComposerContext(form, sessionId);
  await touchBox(toolsTrigger);
  await toolsTrigger.focus();
  await page.keyboard.press("Enter");
  const menu = page.getByRole("menu");
  await expect(menu).toBeVisible();
  await expect(menu).toBeInViewport({ ratio: 1 });
  await expect(menu.getByRole("menuitem", { name: /^(Attach files|파일 첨부)$/ })).toBeVisible();
  const contextItem = menu.locator('[data-composer-picker="context"]');
  await expect(contextItem).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
  await expect(toolsTrigger).toBeFocused();
  await toolsTrigger.tap();
  await expect(menu).toBeInViewport({ ratio: 1 });
  await contextItem.tap();
  await expect(menu).toBeHidden();
  const panel = page.getByRole("dialog", { name: /컨텍스트|Context/ });
  await expect(panel).toBeInViewport({ ratio: 1 });
  await expect(panel.getByTestId("context-window-reading")).toHaveAttribute(
    "data-usage-status",
    "unknown",
  );
  await expect(panel.getByRole("button")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(panel).toBeHidden();
  await expect(toolsTrigger).toBeFocused();
}

async function expectRoomControls(page: Page) {
  const form = page.getByTestId("room-composer-form");
  const reply = page.getByTestId("room-reply-target-pill");
  const input = page.getByTestId("room-composer-input");
  const submit = page.getByTestId("room-composer-submit-btn");
  await reply.scrollIntoViewIfNeeded();
  await assertNoStandaloneBotComposerContext(form, `room-controls-${page.viewportSize()!.width}`);
  const initialValue = await input.inputValue();
  const wasEmpty = initialValue.trim().length === 0;
  if (wasEmpty) {
    await expect(submit).toBeVisible();
    await expect(submit).toBeDisabled();
    await input.fill("전송 버튼 확인용 초안");
  }
  await expect(submit).toBeEnabled();
  try {
    const [audience, attach, target, send] = await Promise.all([
      readableBox(page.getByTestId("room-audience-pill").locator("span")),
      touchBox(page.getByTestId("room-attach-btn")),
      touchBox(reply),
      touchBox(submit),
    ]);
    await readableBox(reply.locator("span"));
    expect(attach.right).toBeLessThanOrEqual(target.left);
    expect(target.right).toBeLessThanOrEqual(send.left);
    if (page.viewportSize()!.width <= 390) {
      expect(audience.bottom).toBeLessThanOrEqual(attach.top);
    } else {
      expect(audience.left).toBeGreaterThanOrEqual(attach.right);
      expect(audience.right).toBeLessThanOrEqual(target.left);
    }
    return { audience, attach, target, send };
  } finally {
    if (wasEmpty) {
      await input.fill(initialValue);
      await expect(submit).toBeDisabled();
    }
  }
}

async function expectExample(button: Locator, name: string) {
  const frame = await readableBox(button);
  const label = await readableBox(button.getByText(name, { exact: true }));
  expect(label.left).toBeGreaterThanOrEqual(frame.left);
  expect(label.right).toBeLessThanOrEqual(frame.right);
  expect(label.top).toBeGreaterThanOrEqual(frame.top);
  expect(label.bottom).toBeLessThanOrEqual(frame.bottom);
  return frame;
}

async function expectSharedIconActions(
  tools: Locator,
  {
    attachName,
    submitName,
    expectVoice = false,
  }: { attachName: RegExp; submitName: RegExp; expectVoice?: boolean },
) {
  const attach = tools.getByRole("button", { name: attachName });
  const submit = tools.getByRole("button", { name: submitName });
  await expect(attach).toHaveCount(1);
  await expect(attach).toBeVisible();
  await expect(attach).toHaveText("");
  await expect(attach.locator("svg")).toBeVisible();
  await expect(attach.locator("span")).toHaveCount(0);
  if (expectVoice) {
    const mic = tools.getByRole("button", { name: /받아쓰기|Dictat/ });
    await expect(mic).toHaveCount(1);
    await expect(mic).toBeVisible();
    await expect(mic.locator("svg")).toBeVisible();
  }
  await expect(submit).toHaveCount(1);
  await expect(submit).toBeVisible();
  await expect(submit).toHaveText("");
  await expect(submit.locator("svg")).toBeVisible();
  await expect(tools.locator(".message-submit-label")).toHaveCount(0);
  await expect(tools.locator(".pm-permission")).toHaveCount(0);
  await expect(tools.getByText(/읽기 전용|Read-only/)).toHaveCount(0);
  await expect(tools.getByRole("button", { name: /^(더보기|More)$/ })).toHaveCount(0);
  await expect(tools.locator(".message-more")).toHaveCount(0);
}

async function expectStartComposer(page: Page, project?: string, expectTarget = false) {
  const start = page.getByTestId("role-chat-start");
  const composer = start.locator("fieldset.message-box");
  const overflow = await start.evaluate((el) =>
    [document.documentElement, el].map((area) => area.scrollWidth - area.clientWidth),
  );
  expect(overflow, "Page and start area must not scroll sideways").toEqual([0, 0]);
  const frame = await readableBox(composer);
  await expect(composer.getByTestId("execution-location-bar")).toHaveCount(0);
  await expect(composer.getByText(/읽기 전용/)).toHaveCount(0);
  await expect(composer.locator(".message-shortcuts")).toHaveCount(0);
  await expect(composer.getByRole("button", { name: /^@\s*(멘션|Mention)$/ })).toHaveCount(0);
  await expect(composer.getByRole("button", { name: /^\/\s*(스킬|Skills)$/ })).toHaveCount(0);
  await expect(page.getByTestId("read-only-badge")).toHaveCount(0);
  const hint = start.getByTestId("role-first-message-hint");
  await expect(hint).toHaveText(
    `메시지를 보내면 ${project ? "프로젝트" : "홈 대화"}가 시작됩니다.`,
  );
  const guidance = await readableBox(hint);
  const field = composer.locator(".message-body");
  expect(await field.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
  if (
    await field.evaluate(
      (el) =>
        el.matches(":focus") &&
        el instanceof HTMLTextAreaElement &&
        el.selectionStart === el.value.length,
    )
  ) {
    await expect
      .poll(() =>
        field.evaluate(
          (el) =>
            el.scrollHeight -
            el.clientHeight -
            el.scrollTop -
            Number.parseFloat(getComputedStyle(el).paddingBottom),
        ),
      )
      .toBeLessThanOrEqual(4);
  }
  expect(guidance.top).toBeGreaterThanOrEqual(frame.bottom);
  expect(guidance.left).toBeGreaterThanOrEqual(frame.left);
  expect(guidance.right).toBeLessThanOrEqual(frame.right);
  for (const content of [
    await visibleBox(composer.locator(".message-body")),
    await readableBox(composer.locator(".message-tools")),
  ]) {
    expect(content.left).toBeGreaterThan(frame.left);
    expect(content.right).toBeLessThan(frame.right);
    expect(content.top).toBeGreaterThan(frame.top);
    expect(content.bottom).toBeLessThan(frame.bottom);
  }
  const tools = composer.locator(".message-tools");
  await expectToolbarRow(tools);
  await expectSharedIconActions(tools, {
    attachName: /^(Attach files|파일 첨부)$/,
    submitName: /^(Send|보내기|전송)$/,
    expectVoice: true,
  });
  await expect(tools.locator('button[data-composer-picker="model"]')).toHaveCount(1);
  await expect(tools.locator('[data-composer-picker="context"]')).toHaveCount(0);
  await expect(tools.getByRole("link")).toHaveCount(0);
  if (project || !expectTarget) {
    await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
  } else {
    await expectHomeTargetAboveComposer(page);
  }
  return { frame, guidance };
}

async function expectSelectedCandidate(list: Locator) {
  const option = list.getByRole("option", { selected: true });
  await expect(option).toBeVisible();
  await expect
    .poll(() =>
      option.evaluate((row) => {
        const style = getComputedStyle(row);
        const reference = document.createElement("span");
        reference.style.background = "var(--s3)";
        reference.hidden = true;
        row.append(reference);
        const background = getComputedStyle(reference).backgroundColor;
        reference.remove();
        return {
          selected: style.backgroundColor === background,
          emphasis: style.fontWeight,
          inline: style.paddingInline === style.getPropertyValue("--s3u").trim(),
          block: style.paddingBlock === style.getPropertyValue("--s2u").trim(),
        };
      }),
    )
    .toEqual({ selected: true, emphasis: "600", inline: true, block: true });
}

async function expectToolbarRow(tools: Locator) {
  const frame = await readableBox(tools);
  await expect(tools.locator(".message-shortcuts")).toHaveCount(0);
  const controls = await tools.locator("button:visible, select:visible").evaluateAll((nodes) =>
    nodes.map((node) => {
      const r = node.getBoundingClientRect();
      return {
        center: r.y + r.height / 2,
        left: r.left,
        right: r.right,
        top: r.top,
        attach: node.classList.contains("message-attach"),
      };
    }),
  );
  const attach = controls.filter((control) => control.attach);
  const rest = controls.filter((control) => !control.attach);
  expect(attach.length).toBeLessThanOrEqual(1);
  const buttonRow = [...attach, ...rest];
  expect(buttonRow.length).toBeGreaterThanOrEqual(2);
  for (const [index, control] of buttonRow.entries()) {
    expect(Math.abs(control.center - (buttonRow[0]?.center ?? Number.NaN))).toBeLessThanOrEqual(1);
    expect(control.left).toBeGreaterThanOrEqual(buttonRow[index - 1]?.right ?? frame.left);
    expect(control.right).toBeLessThanOrEqual(frame.right);
  }
}

test.use({ hasTouch: true });

for (const displayName of ["Discovered Claude", "Lite"]) {
  test(`#1042 role chat keeps the model picker and send controls on one line for ${displayName}`, async ({
    page,
  }, info) => {
    const server = await startE2eServer({
      pinPath: true,
      env: (base, env) => withClaudeDiscovery(base, env, displayName),
    });
    try {
      const role = { provider: "claude", model: discoveredModel };
      await api(server, page, "POST", "/setup/complete", {});
      await api(server, page, "PATCH", "/settings", {
        providers: { allowlist: [{ ...role, account: "default" }], pm: role, orchestrator: role },
      });
      const { project } = await api<{ project: { id: string; name: string } }>(
        server,
        page,
        "POST",
        "/projects",
        {
          source: { type: "local", path: server.repo },
        },
      );
      await api(server, page, "POST", "/orchestration/orchestrator/messages", { content: "상태" });
      await api(server, page, "POST", `/orchestration/projects/${project.id}/pm/messages`, {
        content: "상태",
      });
      await page.goto(server.launchUrl);
      for (const path of ["/home", `/projects/${project.id}`]) {
        await page.goto(server.url + path);
        const tools = page.locator(".message-tools");
        const model = tools.locator('[data-composer-picker="model"]');
        await expect(model).toHaveCount(1);
        await expect(model).toHaveAccessibleName(new RegExp(displayName));
        const body = page.locator(".message-body");
        if (path !== "/home") {
          await body.fill("/pm");
          await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
          await body.fill("/project");
          await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
        }
        await body.fill("이번 주 진행 상황을 정리해 주세요.");
        for (const width of [320, 360, 390, 1280]) {
          await page.setViewportSize({ width, height: 740 });
          await expectToolbarRow(tools);
          await expectSharedIconActions(tools, {
            attachName: /^(Attach files|파일 첨부)$/,
            submitName: /^(Send|전송)$/,
            expectVoice: true,
          });
          await expect(tools.getByRole("link")).toHaveCount(0);
          await expect(tools.locator('[data-composer-picker="context"]')).toHaveCount(0);
          const trigger = await readableBox(model);
          const mic = await readableBox(tools.getByRole("button", { name: /받아쓰기|Dictat/ }));
          const send = await readableBox(tools.getByRole("button", { name: /^(Send|전송)$/ }));
          expect(trigger.right).toBeLessThanOrEqual(mic.left);
          expect(mic.right).toBeLessThanOrEqual(send.left);
          const capture = displayName === "Discovered Claude" && path === "/home";
          await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
          if (capture) {
            await page.locator(".message-dock").screenshot({
              path: info.outputPath(`home-${width}.png`),
              animations: "disabled",
            });
          }
          if (capture && (width === 360 || width === 1280)) {
            await body.fill("/pm");
            const targetPicker = page.getByTestId("home-project-target-picker");
            const targetLabel = page.getByTestId("home-project-target-label");
            const targetSelect = page.getByTestId("home-project-target-select");
            const targetClear = page.getByTestId("home-project-target-clear");
            await expect(targetPicker).toHaveAttribute("data-selected", "false");
            await expect(targetLabel).toHaveText(/^(프로젝트 지정|Set project)$/);
            await expect(targetClear).toHaveCount(0);
            await expectHomeTargetAboveComposer(page);
            if (width === 360) {
              await expect(tools.locator(".message-more")).toHaveCount(0);
              await expect(tools.locator(".message-shortcuts")).toHaveCount(0);
            }
            await targetSelect.selectOption(project.id);
            await expect(body).toHaveValue("");
            await expect(targetPicker).toHaveAttribute("data-selected", "true");
            await expect(targetSelect).toHaveValue(project.id);
            await expect(targetLabel).toHaveText(project.name);
            await expect(targetClear).toBeVisible();
            await body.fill("이번 주 진행 상황을 정리해 주세요.");
            await expectHomeTargetAboveComposer(page);
            await page.locator(".message-dock").screenshot({
              path: info.outputPath(`home-target-selected-${width}.png`),
              animations: "disabled",
            });
            await targetClear.tap();
            await expect(targetPicker).toHaveCount(0);
            await expect(body).toHaveValue("이번 주 진행 상황을 정리해 주세요.");
          }
          if (capture && (width === 320 || width === 1280)) {
            const attach = tools.getByRole("button", { name: /^(Attach files|파일 첨부)$/ });
            await expect(attach).toHaveText("");
            if (width === 320) await attach.focus();
            else await attach.hover();
            const hint = page.getByRole("tooltip", { name: /^(추가|Add)$/ });
            await expect(hint).toBeVisible();
            const tooltip = page.locator('[data-slot="tooltip-content"]');
            await expect(tooltip).toHaveAttribute("data-side", "top");
            await expect(tooltip).toBeInViewport({ ratio: 1 });
            const frame = await visibleBox(page.locator(".message-box"));
            await expect
              .poll(() => tooltip.evaluate((el) => el.getBoundingClientRect().bottom))
              .toBeLessThanOrEqual(frame.top);
            await page.screenshot({
              path: info.outputPath(
                width === 320 ? "attach-focus-320.png" : "attach-hover-1280.png",
              ),
              animations: "disabled",
            });
            await page.keyboard.press("Escape");
            await expect(hint).toHaveCount(0);
          }
          if (path !== "/home") {
            await expect(
              page
                .getByRole("main")
                .locator('[data-slot="page-header"]')
                .getByRole("button", { name: /^(설정|Settings)$/ }),
            ).toBeVisible();
          }
          await model.click();
          const modelPicker = page.getByTestId("model-picker");
          await expect(modelPicker).toBeVisible();
          await expect(modelPicker).toBeInViewport({ ratio: 1 });
          await expect(
            modelPicker.getByRole("combobox", { name: "Models", exact: true }),
          ).toBeFocused();
          await expect(modelPicker.locator('[data-composer-picker="context"]')).toHaveCount(0);
          const contextHeading = modelPicker.getByRole("heading", {
            name: /^(대화 문맥|Context window)$/,
          });
          const contextReading = modelPicker.getByTestId("context-window-reading");
          const contextSection = modelPicker
            .locator("section")
            .filter({ has: page.getByTestId("context-window-reading") });
          await expect(contextSection).toHaveCount(1);
          await contextSection.scrollIntoViewIfNeeded();
          await expect(contextReading).toHaveAttribute("data-usage-status", /^(observed|unknown)$/);
          await expect(contextReading).toHaveText(/^(—|.+tokens.*)$/);
          const pickerBox = await visibleBox(modelPicker);
          const contextBox = await readableBox(contextSection);
          const headingBox = await readableBox(contextHeading);
          const readingBox = await readableBox(contextReading);
          for (const box of [contextBox, headingBox, readingBox]) {
            expect(box.left).toBeGreaterThanOrEqual(pickerBox.left);
            expect(box.right).toBeLessThanOrEqual(pickerBox.right);
            expect(box.top).toBeGreaterThanOrEqual(pickerBox.top);
            expect(box.bottom).toBeLessThanOrEqual(pickerBox.bottom);
          }
          if (capture) {
            await page.screenshot({
              path: info.outputPath(`context-${width}.png`),
              animations: "disabled",
            });
          }
          await page.keyboard.press("Escape");
          await expect(modelPicker).toBeHidden();
          await expect(model).toBeFocused();
          const compactIcon = model.locator(".model-compact-icon");
          const available = await tools
            .locator(".message-role-options")
            .evaluate((el) => el.clientWidth);
          if (available < 155) {
            await expect(compactIcon).toBeVisible();
            await expect(compactIcon).toBeInViewport({ ratio: 1 });
            await expect(model.locator(".truncate")).toBeHidden();
            await touchBox(model);
            continue;
          }
          await expect(compactIcon).toBeHidden();
          const arrow = await model.locator(":scope > svg:last-child").boundingBox();
          if (!arrow) throw new Error("Missing model picker chevron");
          expect(trigger.right - arrow.x - arrow.width).toBeCloseTo(12);
          await expect(model.locator(".truncate")).toBeVisible();
        }
      }
    } finally {
      await server.stop();
    }
  });
}

test("#1042 short project screen keeps file and slash suggestions reachable", async ({ page }) => {
  const server = await startE2eServer({ pinPath: true, env: withClaudeDiscovery });
  try {
    await api(server, page, "POST", "/setup/complete", {});
    await api(server, page, "PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api<{ project: { id: string } }>(server, page, "POST", "/projects", {
      name: "자료집 편집",
      source: { type: "local", path: server.repo },
    });
    await page.goto(server.launchUrl);
    await page.setViewportSize({ width: 320, height: 410 });
    for (const active of [false, true]) {
      if (active) {
        await api(server, page, "POST", `/orchestration/projects/${project.id}/pm/messages`, {
          content: "상태",
        });
      }
      await page.goto(`${server.url}/projects/${project.id}`);
      const field = page.getByTestId("project-chat-view").locator(".message-body");
      const header = page.locator('[data-slot="page-header"]');
      const list = page.getByRole("listbox");
      await expect(field).toBeVisible();
      const dock = page.getByTestId("project-chat-view").locator(".message-dock");
      for (const [height, padding] of [
        [540, "0px"],
        [541, "4px"],
        [410, "0px"],
      ] as const) {
        await page.setViewportSize({ width: 320, height });
        await expect(dock).toHaveCSS("padding-top", padding);
        await expect(dock).toHaveCSS("padding-bottom", padding);
      }
      const initial = await visibleBox(header);
      for (const action of ["touch", "mouse", "keyboard", "escape"]) {
        await header.hover();
        await field.fill(action === "escape" ? "/" : "@");
        const options = list.getByRole("option");
        await expect(options.nth(1)).toBeVisible();
        await visibleBox(page.locator(".candidate-title"));
        await visibleBox(list);
        await visibleBox(field);
        await visibleBox(header.getByRole("heading"));
        await visibleBox(page.getByTestId("project-tabs"));
        if (action === "escape") {
          await field.press("ArrowDown");
          await visibleBox(options.nth(1));
          await field.press("Escape");
        } else {
          const picked = options.nth(1);
          await visibleBox(picked);
          const name = await picked.textContent();
          if (action === "touch") await picked.tap();
          if (action === "mouse") await picked.click();
          if (action === "keyboard") {
            await field.press("ArrowDown");
            await field.press("Enter");
          }
          await expect(field).toHaveValue(`@${name} `);
        }
        await expect(list).toBeHidden();
        await expect(field).toBeFocused();
        await visibleBox(field);
        await visibleBox(page.getByTestId("project-chat-view").locator(".message-tools"));
        await touchBox(page.getByRole("button", { name: "전송", exact: true }));
        expect((await visibleBox(header)).bottom).toBe(initial.bottom);
        await field.fill("");
      }
    }
  } finally {
    await server.stop();
  }
});

test("#2377 short home screen tightens the suggestion menu above the target row", async ({
  page,
}, info) => {
  const server = await startE2eServer({ pinPath: true, env: withClaudeDiscovery });
  try {
    await api(server, page, "POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>(server, page, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await page.goto(server.launchUrl);
    await page.setViewportSize({ width: 320, height: 541 });
    await page.goto(`${server.url}/home`);
    const composer = page.locator(".voice-composer");
    const field = composer.locator(".message-body");
    await field.fill("/pm");
    await page.getByTestId("home-project-target-select").selectOption(project.id);
    await expect(field).toHaveValue("");
    await expect(composer.locator(".message-above")).toBeVisible();
    await field.fill("/");
    const menu = composer.locator(".candidate-menu");
    const title = menu.locator(".candidate-title");
    await expect(menu).toBeVisible();
    for (const [height, margin, padding] of [
      [541, "8px", "6px"],
      [410, "2px", "2px"],
    ] as const) {
      await page.setViewportSize({ width: 320, height });
      await expect(menu).toHaveCSS("margin-bottom", margin);
      await expect(title).toHaveCSS("padding-top", padding);
      await page.screenshot({
        path: info.outputPath(`home-menu-${height}.png`),
        animations: "disabled",
      });
    }
  } finally {
    await server.stop();
  }
});

for (const theme of ["dark", "light"] as const) {
  test(`#1215 ${theme}: project context, drafts, recipients and server receipts`, async ({
    page,
  }, info) => {
    test.setTimeout(60_000);
    await page.addInitScript((preference) => {
      localStorage.setItem("codeden.theme", JSON.stringify({ state: { preference }, version: 0 }));
    }, theme);
    const server = await startE2eServer({ pinPath: true, env: withClaudeDiscovery });
    const projectsRoot = mkdtempSync(join(tmpdir(), "afdesk-1193-e2e-"));
    const writeRequests: { method: string; url: string }[] = [];

    try {
      await page.goto(server.launchUrl);
      await api(server, page, "POST", "/setup/complete", {});
      await api(server, page, "PATCH", "/settings", {
        appearance: { theme, language: "ko" },
        providers: {
          allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
          pm: { provider: "claude", model: discoveredModel },
          orchestrator: { provider: "claude", model: discoveredModel },
        },
      });

      const specs: { slug: string; name: string }[] = [
        { slug: "proj-01-booking", name: "예약 안내문 교정" },
        { slug: "proj-02-recordings", name: "녹취 기록" },
        { slug: "proj-03-maps", name: "안내 지도" },
      ];
      const longName = `자료집 교정 ${"LongProjectName".repeat(4)}`;
      specs.push({ slug: "proj-04-long", name: longName });
      for (let i = 5; i <= 24; i += 1) {
        const nn = String(i).padStart(2, "0");
        specs.push({ slug: `proj-${nn}-extra`, name: `샘플 프로젝트 ${nn}` });
      }

      const createdProjects: { id: string; name: string }[] = [];
      for (const spec of specs) {
        const dir = join(projectsRoot, spec.slug);
        mkdirSync(dir, { recursive: true });
        writeFileSync(join(dir, "README.md"), `# ${spec.name}\n`, "utf8");
        const res = await api<{ id?: string; project?: { id: string } }>(
          server,
          page,
          "POST",
          "/projects",
          {
            name: spec.name,
            defaultProvider: "claude",
            source: { type: "local", path: dir },
          },
        );
        const id = res.id ?? res.project?.id;
        expect(id).toBeTruthy();
        createdProjects.push({ id: id as string, name: spec.name });
      }

      await api(server, page, "POST", "/bots", {
        botId: "bot-release-lead",
        slug: "bot-release-lead",
        displayName: "릴리즈 리더",
        role: "coordinator",
        agentHarness: "claude",
        model: discoveredModel,
      });
      await api(server, page, "POST", "/bots", {
        botId: "bot-qa-check",
        slug: "bot-qa-check",
        displayName: "품질 점검",
        role: "coding",
        agentHarness: "claude",
        model: discoveredModel,
      });
      await api(server, page, "POST", "/bots/rooms", {
        roomId: "room-release-check",
        name: "릴리즈 점검",
        mode: "coordinator",
        coordinatorBotId: "bot-release-lead",
        members: ["bot-release-lead", "bot-qa-check"],
        autoRun: false,
      });

      const beforeSnap = await api<{ sessions: unknown[] }>(server, page, "GET", "/snapshot");
      const initialSessionCount = beforeSnap.sessions.length;

      page.on("request", (req) => {
        const method = req.method();
        const url = req.url();
        if (!url.startsWith(server.url)) return;
        if (["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
          if (!url.includes("/api/policy/evaluate")) {
            writeRequests.push({ method, url });
          }
        }
      });

      const capture = (name: string) =>
        page.screenshot({
          path: info.outputPath(`${theme}-${name}.png`),
          animations: "disabled",
        });

      const resize = async (size: { width: number; height: number }) => {
        await page.setViewportSize(size);
        await expect(page.locator('[role="separator"][aria-label="Resize sidebar"]')).toHaveCount(
          size.width >= 1280 ? 1 : 0,
        );
      };

      const captureOtherSizes = async (name: string, prepare: () => Promise<unknown>) => {
        const original = page.viewportSize();
        if (!original) throw new Error("Expected a fixed viewport");
        for (const { width, height, label } of startSizes) {
          if (width === original.width && height === original.height) continue;
          await resize({ width, height });
          await prepare();
          await capture(`${name}-${label}`);
        }
        await resize(original);
      };

      await test.step("neutral Home shows 3 cards and produces 0 writes", async () => {
        await page.setViewportSize({ width: 1280, height: 800 });
        await page.goto(`${server.url}/home`);
        await expect(page.getByTestId("home-d-guide")).toBeVisible();
        await expect
          .poll(() => page.locator("html").evaluate((el) => el.classList.contains("dark")))
          .toBe(theme === "dark");
        await expect(page.getByText("무엇을 도와드릴까요?")).toBeVisible();
        await expect(page.getByTestId("home-starter-writing")).toBeVisible();
        await expect(page.getByTestId("home-starter-todo")).toBeVisible();
        await expect(page.getByTestId("home-starter-resume-project")).toBeVisible();
        await expect(page.getByText(/풀 리퀘스트/)).toHaveCount(0);
        await expect(page.getByText(/QA 상태/)).toHaveCount(0);
        await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
        await expectStartComposer(page);
        await capture("home-1280");
        await captureOtherSizes("home", () => expectStartComposer(page));
        const field = page.getByLabel("메시지", { exact: true });
        for (const width of [320, 360, 390]) {
          await resize({ width, height: 410 });
          await field.fill("한글 입력 중입니다 ".repeat(8) + "@");
          const bot = page.getByRole("option", { name: "품질 점검, bot" });
          await expect(bot).toBeVisible();
          await expectStartComposer(page);
          await field.fill("검토 @품질");
          await expect(bot).toBeInViewport({ ratio: 1 });
          await expectSelectedCandidate(page.getByRole("listbox"));
          await capture("mention-" + width);
          await bot.tap();
          await expect(field).toHaveValue("검토 @bot-qa-check ");
          await expect(page.getByRole("listbox")).toBeHidden();
          await field.fill("@없는봇");
          await field.press("Enter");
          await expect(field).toHaveValue("@없는봇");
          await field.fill("/");
          const list = page.getByRole("listbox");
          await expect(list.getByRole("option").first()).toBeVisible();
          await expectSelectedCandidate(list);
          await expect(list).toBeInViewport({ ratio: 1 });
          await expect(field).toBeInViewport({ ratio: 1 });
          await capture("keyboard-" + width);
          await field.press("Escape");
          await expect(list).toBeHidden();
          await field.fill("");
        }
        await resize({ width: 1280, height: 800 });

        await page.getByTestId("home-starter-todo").click();
        const composer = page.getByLabel("메시지", { exact: true });
        await expect(composer).toHaveValue(
          "다음에 할 일을 우선순위와 순서대로 정리해 줘. 먼저 확인할 점도 함께 적어 줘.",
        );
        expect(writeRequests).toHaveLength(0);
      });

      await test.step("starter-overwrite-dialog supports keep, append with whitespace+newline+attachment, undo, and replace+undo", async () => {
        const composer = page.getByLabel("메시지", { exact: true });
        const originalDraft = "  첫 줄 메모\n둘째 줄 메모  ";
        await composer.fill(originalDraft);
        await composer.evaluate((el, b64) => {
          const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
          const file = new File([bytes], "note.png", { type: "image/png" });
          const dt = new DataTransfer();
          dt.items.add(file);
          el.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, clipboardData: dt }));
        }, PNG_B64);
        await expect(page.getByRole("button", { name: "Remove note.png" })).toBeVisible();

        await page.getByTestId("home-starter-writing").click();
        const dialog = page.getByTestId("starter-overwrite-dialog");
        await expect(dialog).toBeVisible();
        await expect(dialog.getByTestId("starter-overwrite-attachments")).toContainText("1개");
        await capture("overwrite-1280");
        await captureOtherSizes("overwrite", () => expect(dialog).toBeInViewport());
        await dialog.getByTestId("starter-overwrite-keep").click();
        await expect(dialog).toBeHidden();
        await expect(composer).toHaveValue(originalDraft);

        await page.getByTestId("home-starter-todo").click();
        await expect(dialog).toBeVisible();
        await dialog.getByTestId("starter-overwrite-append").click();
        await expect(composer).toHaveValue(
          `${originalDraft}\n다음에 할 일을 우선순위와 순서대로 정리해 줘. 먼저 확인할 점도 함께 적어 줘.`,
        );
        await expect(page.getByRole("button", { name: "Remove note.png" })).toBeVisible();

        const undo = page.getByTestId("starter-undo-replace");
        await expect(undo).toBeInViewport({ ratio: 1 });
        await capture("undo-1280");
        await captureOtherSizes("undo", () => undo.scrollIntoViewIfNeeded());
        await undo.click();
        await expect(composer).toHaveValue(originalDraft);
        await expect(page.getByRole("button", { name: "Remove note.png" })).toBeVisible();

        await page.getByTestId("home-starter-writing").click();
        await expect(dialog).toBeVisible();
        await dialog.getByTestId("starter-overwrite-replace").click();
        await expect(composer).toHaveValue(
          "아래 메모를 읽고 핵심이 잘 드러나게 자연스럽게 다듬어 줘. 보내기 전에 내가 확인할 수 있게 초안으로만 보여 줘.",
        );
        await page.getByTestId("starter-undo-replace").click();
        await expect(composer).toHaveValue(originalDraft);
        expect(writeRequests).toHaveLength(0);
      });

      await test.step("24-project picker searches and opens non-GitHub project with neutral starters and SPA draft isolation", async () => {
        const projA = createdProjects[0];
        const projB = createdProjects[1];
        expect(projA).toBeTruthy();
        expect(projB).toBeTruthy();

        await page.setViewportSize({ width: 390, height: 844 });
        await page.getByTestId("home-starter-resume-project").tap();
        const picker = page.getByTestId("home-project-picker-dialog");
        await expect(picker).toBeVisible();
        await expect(picker.getByTestId("home-project-picker-count")).toContainText("24개");
        const last = picker.locator('[data-testid^="home-project-picker-item-"]').last();
        await last.scrollIntoViewIfNeeded();
        await expect(last).toBeInViewport({ ratio: 1 });
        expect((await last.boundingBox())?.height).toBeGreaterThanOrEqual(44);

        const search = picker.getByTestId("home-project-picker-search");
        await search.fill("예약 안내문");
        await expect(picker.getByTestId("home-project-picker-count")).toContainText("1개");
        await search.press("Tab");
        const choice = picker.getByTestId(`home-project-picker-item-${projA?.id}`);
        await expect(choice).toBeFocused();
        await capture("picker-390");
        await captureOtherSizes("picker", () => expect(choice).toBeFocused());
        await choice.press("Enter");
        await expect(picker).toBeHidden();

        await expect(page.getByTestId("pm-d-guide")).toBeVisible();
        await expect(page.getByTestId("pm-project-context-pill")).toContainText("예약 안내문 교정");
        await page.setViewportSize({ width: 1440, height: 900 });
        await expect(page.getByTestId("pm-starter-writing")).toBeVisible();
        await expect(page.getByTestId("pm-starter-todo")).toBeVisible();
        await expect(page.getByTestId("pm-starter-status")).toBeVisible();
        await expect(page.getByTestId("pm-starter-issues")).toHaveCount(0);
        await expect(page.getByText(/풀 리퀘스트/)).toHaveCount(0);

        const pmComposer = page.getByLabel("메시지", { exact: true });
        await pmComposer.fill("예약 전용 초안");

        const linkB = page.locator(`aside a[href="/projects/${projB?.id}"]`).first();
        await expect(linkB).toBeVisible();
        const actions = page.getByTestId(`sidebar-project-new-task-${projB?.id}`);
        const projectBox = await linkB.boundingBox();
        const actionsBox = await actions.boundingBox();
        expect(projectBox && projectBox.x + projectBox.width).toBeLessThanOrEqual(
          actionsBox?.x ?? 0,
        );
        await capture("project-switch");
        await captureOtherSizes("project-switch", () =>
          expect(pmComposer).toHaveValue("예약 전용 초안"),
        );
        await linkB.click();
        await expect(page.getByTestId("pm-project-context-pill")).toContainText("녹취 기록");
        await expect(page.getByLabel("메시지", { exact: true })).toHaveValue("");

        const linkA = page.locator(`aside a[href="/projects/${projA?.id}"]`).first();
        await linkA.click();
        await expect(page.getByTestId("pm-project-context-pill")).toContainText("예약 안내문 교정");
        await expect(page.getByLabel("메시지", { exact: true })).toHaveValue("예약 전용 초안");
        expect(writeRequests).toHaveLength(0);
      });

      await test.step("a long project title and every example scroll above the input", async () => {
        const project = createdProjects[3];
        if (!project) throw new Error("Expected a long project name");
        const guide = page.getByTestId("pm-d-guide");
        const header = page.getByRole("heading", { level: 1, name: longName, exact: true });
        const title = guide.getByRole("heading", { name: longName, exact: true });
        const input = page.getByLabel("메시지", { exact: true });
        const writing = guide.getByTestId("pm-starter-writing");
        const todo = guide.getByTestId("pm-starter-todo");
        const status = guide.getByTestId("pm-starter-status");
        const hint = guide.getByTestId("pm-edit-before-send-hint");
        for (const { width, height, label } of startSizes) {
          await page.setViewportSize({ width, height });
          await page.goto(`${server.url}/projects/${project.id}`);
          await expect(title).toBeInViewport({ ratio: 1 });
          await expect(hint).toHaveText("보내기 전에 내용을 고칠 수 있어요.");
          await expect(input).toBeInViewport({ ratio: 1 });
          await capture(`project-${label}`);
          const initial = await expectStartComposer(page, longName);
          const pageTitle = await visibleBox(header);
          const heading = await visibleBox(title);
          for (const item of [header, title]) {
            await expect(item.getByTitle(longName, { exact: true })).toHaveText(longName);
          }
          expect(pageTitle.bottom).toBeLessThanOrEqual(heading.top);

          const expectExamples = async (composerTop: number) => {
            const [first, second, third, editHint] = await Promise.all([
              expectExample(writing, "글 다듬기"),
              expectExample(todo, "할 일 정리하기"),
              expectExample(status, "현재 상태 정리하기"),
              readableBox(hint),
            ]);
            for (const card of [first, second, third]) {
              expect(card.bottom).toBeLessThanOrEqual(editHint.top);
            }
            expect(editHint.bottom).toBeLessThanOrEqual(composerTop);
            if (width === 1280) {
              expect(first.right).toBeLessThanOrEqual(second.left);
              expect(second.right).toBeLessThanOrEqual(third.left);
            } else {
              expect(first.bottom).toBeLessThanOrEqual(second.top);
              expect(second.bottom).toBeLessThanOrEqual(third.top);
            }
            return { first, second, third, editHint };
          };
          const initialExamples =
            width === 1280
              ? await expectExamples(initial.frame.top)
              : { first: await expectExample(writing, "글 다듬기") };
          const { first } = initialExamples;
          expect(heading.bottom).toBeLessThanOrEqual(first.top);
          expect(first.bottom).toBeLessThanOrEqual(initial.frame.top);

          await page.mouse.move((first.left + first.right) / 2, (first.top + first.bottom) / 2);
          const starters = page.getByTestId("role-chat-starters");
          const scrollTop = await starters.evaluate((el) => el.getBoundingClientRect().top);
          await page.mouse.wheel(0, Math.floor(first.top - scrollTop));
          await expect.poll(() => starters.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
          await expect(hint).toBeInViewport({ ratio: 1 });
          await capture(`examples-${label}`);
          const scrolled = await expectStartComposer(page, longName);
          const examples = await expectExamples(scrolled.frame.top);
          const titleRatio = await title.evaluate((el) => {
            const { promise, resolve } = Promise.withResolvers<number>();
            const observer = new IntersectionObserver(([entry]) => {
              if (!entry) return;
              observer.disconnect();
              resolve(entry.intersectionRatio);
            });
            observer.observe(el);
            return promise;
          });
          expect([0, 1], "Scrolling to the hint must not slice the project title").toContain(
            titleRatio,
          );
          await info.attach(`${theme}-geometry-${label}`, {
            contentType: "application/json",
            body: JSON.stringify({
              width,
              height,
              pageTitle,
              heading,
              initial,
              initialExamples,
              scrolled,
              examples,
              titleRatio,
            }),
          });
        }
        await guide.getByTestId("pm-starter-status").tap();
        await expect(input).toBeFocused();
        await expect(input).toBeInViewport({ ratio: 1 });
        await expect(input).not.toHaveValue("");
        await page.setViewportSize({ width: 1440, height: 900 });
      });

      await test.step("focused PM start keeps shared icon-only actions on one line without default permission", async () => {
        const pmProject = createdProjects[1];
        if (!pmProject) throw new Error("Expected a project for focused PM start");
        await page.goto(`${server.url}/projects/${pmProject.id}/pm`);
        const tools = page.locator(".message-tools");
        const input = page.getByRole("textbox", { name: /^(메시지|Message)$/ });
        const attachButton = tools.getByRole("button", { name: /^(Attach files|파일 첨부)$/ });
        const submitButton = tools.getByRole("button", { name: /^(Send|보내기|전송)$/ });
        const micButton = tools.getByRole("button", { name: /받아쓰기|Dictat/ });
        const modelTrigger = tools.locator('button[data-composer-picker="model"]');
        for (const [width, height] of [
          [1280, 740],
          [360, 740],
        ] as const) {
          await page.setViewportSize({ width, height });
          await expectToolbarRow(tools);
          await expectSharedIconActions(tools, {
            attachName: /^(Attach files|파일 첨부)$/,
            submitName: /^(Send|보내기|전송)$/,
            expectVoice: true,
          });
          await expect(modelTrigger).toHaveCount(1);
          await expect(tools.getByRole("link")).toHaveCount(0);
          await expect(tools.locator('[data-composer-picker="context"]')).toHaveCount(0);
          await expect(page.locator(".pm-permission")).toHaveCount(0);
          await expect(page.locator(".message-dock").getByText(/읽기 전용|Read-only/)).toHaveCount(
            0,
          );
          await expect(submitButton).toBeVisible();
          await expect(submitButton).toBeDisabled();
          await input.fill("PM 전송 확인용 초안");
          await expect(submitButton).toBeEnabled();
          try {
            const attach = await visibleBox(attachButton);
            const provider = await readableBox(modelTrigger);
            const mic = await visibleBox(micButton);
            const submit = await visibleBox(submitButton);
            expect(attach.right).toBeLessThanOrEqual(provider.left);
            expect(provider.right).toBeLessThanOrEqual(mic.left);
            expect(mic.right).toBeLessThanOrEqual(submit.left);
            await modelTrigger.click();
            const modelPicker = page.getByTestId("model-picker");
            await expect(modelPicker).toBeVisible();
            await expect(
              modelPicker.getByRole("button", { name: /^(설정|Settings)$/ }),
            ).toBeVisible();
            await page.keyboard.press("Escape");
            await expect(modelTrigger).toBeFocused();
          } finally {
            await input.fill("");
            await expect(submitButton).toBeDisabled();
          }
        }
        await page.setViewportSize({ width: 1440, height: 900 });
      });

      await test.step("group room renders audience and reply target pills without writes", async () => {
        await openConversation(
          page,
          `${server.url}/bots?room=room-release-check`,
          "room:room-release-check",
        );
        const audiencePill = page.getByTestId("room-audience-pill");
        const replyTargetPill = page.getByTestId("room-reply-target-pill");
        await expect(audiencePill).toBeVisible();
        await expect(replyTargetPill).toBeVisible();
        await expect(audiencePill).toContainText("공개:");
        await expect(audiencePill).toContainText("릴리즈 리더");
        await expect(audiencePill).toContainText("품질 점검");
        await expect(replyTargetPill).toContainText("답장:");
        const measure = async () => {
          const controls = await expectRoomControls(page);
          await expectSharedIconActions(
            page.getByTestId("room-composer-form").locator(".message-tools"),
            {
              attachName: /^(Input tools|입력 도구)$/,
              submitName: /^(Send|보내기|전송|전송 중\.\.\.)$/,
            },
          );
          await info.attach(`${theme}-room-${page.viewportSize()!.width}`, {
            contentType: "application/json",
            body: JSON.stringify(controls),
          });
        };
        await measure();
        await capture("room");
        await captureOtherSizes("room", measure);
        expect(writeRequests).toHaveLength(0);
      });

      const afterSnap = await api<{ sessions: unknown[] }>(server, page, "GET", "/snapshot");
      expect(afterSnap.sessions.length).toBe(initialSessionCount);
      expect(writeRequests).toHaveLength(0);

      const project = createdProjects[2];
      if (!project) throw new Error("Expected the third project");
      const send = async (path: string, submit: () => Promise<void>) => {
        const [res] = await Promise.all([
          page.waitForResponse(
            (r) => r.request().method() === "POST" && r.url().endsWith(`/api${path}`),
          ),
          submit(),
        ]);
        expect(res.ok(), `${path}: ${res.status()} ${await res.text()}`).toBe(true);
        await info.attach("delivery", {
          contentType: "application/json",
          body: JSON.stringify({
            path,
            status: res.status(),
            request: res.request().postDataJSON(),
            response: await res.json(),
          }),
        });
        return res;
      };

      await test.step("only the explicitly selected group member is asked to reply", async () => {
        const target = { mode: "bot", botId: "bot-qa-check" };
        await page.setViewportSize({ width: 360, height: 740 });
        await page.getByTestId("room-reply-target-pill").tap();
        const member = page.getByTestId(`room-reply-option-bot-${target.botId}`);
        await expect(member).toBeInViewport({ ratio: 1 });
        await member.tap({ trial: true });
        await touchBox(member);
        await member.tap();
        await expect(member).toBeHidden();
        await expect(page.getByTestId("room-reply-target-pill")).toHaveText("답장: 품질 점검");
        await expectRoomControls(page);
        await capture("room-selected-360x740");
        const input = page.getByTestId("room-composer-input");
        const content = "공동 검토 범위를 알려 줘.";
        await input.fill(content);
        expect(writeRequests).toEqual([]);
        const room = "/bots/rooms/room-release-check";
        const res = await send(`${room}/messages`, () =>
          page.getByTestId("room-composer-submit-btn").tap(),
        );
        await page.setViewportSize({ width: 1440, height: 900 });
        expect(res.request().postDataJSON()).toMatchObject({ content, replyTarget: target });
        const result = await api<{ messages: { senderRole: string; content: string }[] }>(
          server,
          page,
          "GET",
          room,
        );
        expect(
          result.messages.filter((m) => m.senderRole === "user").map((m) => m.content),
        ).toEqual([content]);
      });

      await test.step("private request is stored in the chosen bot's own conversation", async () => {
        const bot = "/bots/bot-release-lead";
        await openConversation(page, `${server.url}${bot}`, "bot:bot-release-lead");
        const form = page.getByTestId("bot-run-form");
        await expect(form).toContainText("받는 봇: 릴리즈 리더");
        await capture("private-bot");
        await captureOtherSizes("private-bot", async () => {
          await form.scrollIntoViewIfNeeded();
          const promptInput = page.getByTestId("bot-run-prompt-input");
          const submitButton = page.getByTestId("bot-run-submit-btn");
          await visibleBox(promptInput);
          await expectSharedIconActions(form.locator(".message-tools"), {
            attachName: /^(Input tools|입력 도구)$/,
            submitName: /^(Send|보내기|전송|전송 중\.\.\.)$/,
          });
          await assertNoStandaloneBotComposerContext(
            form,
            `private-bot-${page.viewportSize()!.width}`,
          );
          const initialValue = await promptInput.inputValue();
          const wasEmpty = initialValue.trim().length === 0;
          if (wasEmpty) {
            await expect(submitButton).toBeVisible();
            await expect(submitButton).toBeDisabled();
            await promptInput.fill("전송 버튼 확인용 초안");
          }
          await expect(submitButton).toBeEnabled();
          try {
            const toolsTrigger = await touchBox(page.getByTestId("bot-attach-btn"));
            const label = await visibleBox(
              form.locator('.message-tools button[data-composer-picker="model"]'),
            );
            const send = await touchBox(submitButton);
            expect(toolsTrigger.right).toBeLessThanOrEqual(label.left);
            expect(label.right).toBeLessThanOrEqual(send.left);
          } finally {
            if (wasEmpty) {
              await promptInput.fill(initialValue);
              await expect(submitButton).toBeDisabled();
            }
          }
        });
        const content = "배포 일정을 정리해 줘.";
        await page.getByTestId("bot-run-prompt-input").fill(content);
        const path = `${bot}/messages`;
        await send(path, () => page.getByTestId("bot-run-submit-btn").tap());
        const history = await api<{ messages: { content: string }[] }>(server, page, "GET", path);
        expect(history.messages.filter((m) => m.content === content)).toHaveLength(1);
      });

      await test.step("new conversation shows the same permission in the menu and trigger", async () => {
        await page.goto(`${server.url}/projects/${project.id}/new`);
        const name = page.getByTestId("new-session-project-name");
        await expect(name).toContainText(project.name);
        const tools = page.locator(".message-tools");
        const inputTools = tools.getByRole("button", { name: /^(입력 도구|Input tools)$/ });

        const permissions = page.getByRole("button", { name: "권한", exact: true });
        const draft = page.locator("textarea").first();
        await draft.fill("보내기 전 권한 확인");
        const submit = page.getByRole("button", { name: "전송", exact: true });
        await expect(submit).toBeEnabled();
        await captureOtherSizes("new-session", async () => {
          await readableBox(name);
          await expect(tools.locator(".message-more")).toHaveCount(0);
          if (!(await permissions.isVisible()) && (await inputTools.isVisible())) {
            await inputTools.tap();
            await page
              .getByRole("menuitemcheckbox", { name: /^(더보기|More)$/, checked: false })
              .tap();
          }
          await touchBox(permissions);
          await touchBox(submit);
        });
        await draft.clear();
        await permissions.tap();
        await page
          .getByTestId("permissions-menu")
          .getByText("승인 후 실행", { exact: true })
          .click();
        await expect(permissions).toHaveText("승인 후 실행");
        await name.press("Enter");
        await expect(page).toHaveURL(`${server.url}/projects/${project.id}`);
      });

      await test.step("home routes to the selected PM, with durable proof and working links", async () => {
        await page.goto(`${server.url}/home`);
        const message = page.getByLabel("메시지", { exact: true });
        const remove = page.getByRole("button", { name: "Remove note.png" });
        await expect(remove).toBeVisible();
        await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
        await message.fill("/project");
        await expect(page.getByTestId("home-project-target-label")).toHaveText("프로젝트 지정");
        const picker = page.getByTestId("home-project-target-select");
        await picker.selectOption(project.id);
        await expect(message).toHaveValue("");
        await expect(page.getByTestId("home-project-target-label")).toHaveText(project.name);
        await expect(page.getByTestId("home-project-target-clear")).toBeVisible();
        const content = "표지판 위치를 확인해 줘.";
        await expect(remove).toBeVisible();
        await message.fill(content);
        const writesBefore = writeRequests.length;
        await message.press("Enter");
        const blocked = "프로젝트 담당자 직접 요청에는 첨부 파일을 함께 보낼 수 없어요";
        await expect(page.getByTestId("home-project-request-error")).toContainText(blocked);
        await expect(page.getByText(blocked)).toHaveCount(1);
        await expect(message).toHaveValue(content);
        await expect(picker).toHaveValue(project.id);
        await expect(remove).toBeVisible();
        expect(writeRequests).toHaveLength(writesBefore);
        await expectStartComposer(page, undefined, true);
        await capture("pm-attachment-blocked");
        await captureOtherSizes("pm-attachment-blocked", () =>
          expectStartComposer(page, undefined, true),
        );
        await remove.tap();
        await expect(remove).toBeHidden();
        await expect(message).toHaveValue(content);
        const res = await send("/orchestration/home/project-request", () => message.press("Enter"));
        expect(writeRequests).toHaveLength(writesBefore + 1);
        expect(res.request().postDataJSON()).toMatchObject({
          content,
          targetProjectId: project.id,
        });
        const receipt = await res.json();
        expect(receipt).toMatchObject({ kind: "delivered", projectId: project.id });
        const detail = await api<{ items: { item: { kind: string; input: { text: string } } }[] }>(
          server,
          page,
          "GET",
          `/sessions/${receipt.sessionId}/snapshot`,
        );
        expect(
          detail.items
            .filter(({ item }) => item.kind === "user_message")
            .map(({ item }) => item.input.text),
        ).toEqual([content]);
        await expect(page.getByTestId("home-project-delivered-project")).toHaveAttribute(
          "href",
          `/projects/${project.id}/pm`,
        );
        await expect(page.getByText(blocked)).toHaveCount(0);
        await expectStartComposer(page, undefined, true);
        await capture("pm-delivery");
        await captureOtherSizes("pm-delivery", () => expectStartComposer(page, undefined, true));
        await page.getByTestId("home-project-evidence-link").press("Enter");
        await expect(page).toHaveURL(`${server.url}/sessions/${receipt.sessionId}`);
        await expect(page.getByText(content, { exact: true }).first()).toBeVisible();
      });
      await test.step("Home sends one selected mention to that bot only", async () => {
        await page.goto(`${server.url}/home`);
        await resize({ width: 360, height: 740 });
        const field = page.getByLabel("메시지", { exact: true });
        await expect(field).toHaveValue("");
        const target = page.getByTestId("home-project-target-select");
        await expect(target).toHaveValue(project.id);
        await expect(page.getByTestId("home-project-target-label")).toHaveText(project.name);
        await expectHomeTargetAboveComposer(page);
        await field.fill("@");
        await expect(page.getByRole("option", { name: /README.md/ }).first()).toBeVisible();
        await expect(page.getByRole("option", { name: "품질 점검, bot" })).toHaveCount(0);
        await field.fill("");
        await page.getByTestId("home-project-target-clear").tap();
        await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
        const writes = writeRequests.length;
        await field.fill("@");
        const choice = page.getByRole("option", { name: "품질 점검, bot" });
        await expect(choice).toBeInViewport({ ratio: 1 });
        const candidates = page.getByRole("listbox", { name: "봇" });
        await expect(candidates.getByRole("group", { name: "봇" })).toContainText("품질 점검");
        await expect(candidates.getByRole("group", { name: "파일" })).toHaveCount(0);
        await capture("home-bots");
        await choice.tap();
        await expect(field).toHaveValue("@bot-qa-check ");
        expect(writeRequests).toHaveLength(writes);
        const task = "이번 주 점검 일정을 정리해 줘.";
        await field.pressSequentially("QA");
        await expect(field).toHaveValue("@bot-qa-check QA");
        await field.fill("@bot-qa-check " + task);
        const response = await send("/orchestration/orchestrator/messages", () =>
          page.locator("[data-composer-submit]").tap(),
        );
        expect(response.request().postDataJSON()).toMatchObject({
          input: { text: "@bot-qa-check " + task },
        });
        const receipts = async (id: string) => {
          const history = await api<{ messages: { content: string }[] }>(
            server,
            page,
            "GET",
            "/bots/" + id + "/messages",
          );
          return history.messages.filter((m) => m.content.includes(task)).length;
        };
        await expect.poll(() => receipts("bot-qa-check")).toBe(1);
        expect(await receipts("bot-release-lead")).toBe(0);
      });
    } finally {
      rmSync(projectsRoot, { recursive: true, force: true });
      await server.stop();
    }
  });
}

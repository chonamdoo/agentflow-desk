import { compileGenUiBlockToA2UiSurface } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { parseGenUiBlock } from "../src/bots/genui/genui-content";
import { extractGenUiBlocks } from "../src/bots/genui/genui-store";
import { BotRunRuntime } from "../src/bots/runtime/run-fsm";
import {
  createHarness,
  OWNER,
  post,
  removeHarnessDirs,
} from "../src/routes/bots-mobile-gaps.harness";

afterEach(removeHarnessDirs);

describe("Server GenUI A2UI v1.0 finalized composition & action handling", () => {
  it("accepts A2UI v1.0 surfaces via parseGenUiBlock and fenced ```a2ui blocks while rejecting Tabs/Modal", () => {
    const compiled = compileGenUiBlockToA2UiSurface("surf_shop", {
      kind: "form",
      title: "가게 정보를 채워 주세요",
      submitLabel: "보내기",
      fields: [{ id: "shop", label: "가게 이름", value: "써니 베이커리", required: true }],
    });

    const parsed = parseGenUiBlock(compiled.messages);
    expect(parsed.kind).toBe("form");
    expect(parsed.title).toBe("가게 정보를 채워 주세요");
    expect(parsed.fields[0]).toMatchObject({ id: "shop", value: "써니 베이커리", required: true });

    const extracted = extractGenUiBlocks(
      [
        "입력해 주세요.",
        "```a2ui",
        JSON.stringify(compiled.messages),
        "```",
        "```a2ui",
        JSON.stringify({
          surfaceId: "bad_modal",
          root: "root",
          components: [
            { id: "root", component: "Modal", child: "t" },
            { id: "t", component: "Text", text: "위조" },
          ],
          dataModel: {},
        }),
        "```",
      ].join("\n"),
    );
    expect(extracted).toHaveLength(1);
    expect(extracted[0]?.kind).toBe("form");
  });

  it("emits canonical a2ui v1.0 surface in POST /genui response, rejects non-catalog surfaces with 422, and accepts A2UI action submit payloads", async () => {
    const h = createHarness();
    try {
      const runtime = new BotRunRuntime(h.db, {
        vault: { get: () => null },
        now: () => Date.now(),
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runtime.createRun({
        runId: "run-a2ui-1",
        botId: "bot-fin",
        domain: "custom",
        chainId: "chain-a2ui-1",
        rootPrincipal: "owner",
      });
      runtime.transitionRun("run-a2ui-1", "RUNNING");

      const rejected = await post(h.genUi, "/bot-fin/genui", {
        runId: "run-a2ui-1",
        block: {
          surfaceId: "bad_tabs",
          root: "root",
          components: [
            { id: "root", component: "Card", child: "tabs" },
            { id: "tabs", component: "Tabs", children: [] },
          ],
          dataModel: {},
        },
      });
      expect(rejected.status).toBe(422);

      const formSurface = compileGenUiBlockToA2UiSurface("surf_form_1", {
        kind: "form",
        title: "가게 등록",
        submitLabel: "보내기",
        fields: [{ id: "name", label: "가게 이름", value: "써니", required: true }],
      });
      const created = await post(h.genUi, "/bot-fin/genui", {
        runId: "run-a2ui-1",
        block: formSurface.messages,
      });
      expect(created.status).toBe(201);
      const createdBody = (await created.json()) as {
        blockId: string;
        content: { a2ui?: { version: string; messages: unknown[] } };
      };
      expect(createdBody.content.a2ui?.version).toBe("1.0");
      expect(createdBody.content.a2ui?.messages).toHaveLength(3);

      const spoofAction = await post(
        h.genUi,
        `/bot-fin/genui/${createdBody.blockId}/submit`,
        {
          action: {
            event: { name: "approve", context: { name: "써니 베이커리" } },
          },
        },
        OWNER,
      );
      expect(spoofAction.status).toBe(400);

      const submitted = await post(
        h.genUi,
        `/bot-fin/genui/${createdBody.blockId}/submit`,
        {
          action: {
            surfaceId: createdBody.blockId,
            sourceComponentId: "submit_btn",
            event: {
              name: "genui.submit",
              context: { name: "써니 베이커리" },
            },
          },
        },
        OWNER,
      );
      expect(submitted.status).toBe(201);
      const subJson = (await submitted.json()) as {
        actionClass: string;
        actionName?: string;
        approvalId: string;
      };
      expect(subJson.actionClass).toBe("write_external");
      expect(subJson.actionName).toBe("genui.submit");
      expect(subJson.approvalId).toBeTruthy();
    } finally {
      h.close();
    }
  });
});

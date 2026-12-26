import { describe, expect, it } from "vitest";
import {
  compileGenUiBlockToA2UiSurface,
  evaluateA2UiChecks,
  evaluateA2UiExpression,
  extractA2UiSurface,
  reduceA2UiMessages,
  reevaluateA2UiSurface,
  resolveJsonPointer,
  setJsonPointer,
  validateAndClassifyA2UiSurface,
} from "../src/a2ui";

describe("A2UI v1.0 finalized protocol & catalog contract", () => {
  it("resolves and immutably updates RFC 6901 JSON Pointer bindings while blocking prototype pollution", () => {
    const initial = {
      contact: { firstName: "써니", "a/b": "slash", "t~1": "tilde" },
      items: ["first", "second"],
    };
    expect(resolveJsonPointer(initial, "/contact/firstName")).toBe("써니");
    expect(resolveJsonPointer(initial, "/contact/a~1b")).toBe("slash");
    expect(resolveJsonPointer(initial, "/contact/t~01")).toBe("tilde");
    expect(resolveJsonPointer(initial, "/items/1")).toBe("second");
    expect(resolveJsonPointer(initial, "/__proto__/polluted")).toBeUndefined();

    const updated = setJsonPointer(initial, "/contact/firstName", "베이커리");
    expect(resolveJsonPointer(updated, "/contact/firstName")).toBe("베이커리");
    expect(resolveJsonPointer(initial, "/contact/firstName")).toBe("써니");

    const blocked = setJsonPointer(initial, "/__proto__/polluted", "yes");
    expect((Object.prototype as Record<string, unknown>).polluted).toBeUndefined();
    expect(blocked).toEqual(initial);
  });

  it("strictly rejects Tabs, Modal, unknown components, non-catalog compositions, secret fields, and approval mimicry", () => {
    const tabsSurface = {
      surfaceId: "bad_tabs",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "tabs" },
        { id: "tabs", component: "Tabs", children: [] },
      ],
      dataModel: {},
    };
    const rTabs = validateAndClassifyA2UiSurface(tabsSurface);
    expect(rTabs.ok).toBe(false);
    if (!rTabs.ok) expect(rTabs.code).toBe("rejected_catalog_component");

    const modalSurface = {
      surfaceId: "bad_modal",
      root: "root",
      components: [
        { id: "root", component: "Modal", child: "txt" },
        { id: "txt", component: "Text", text: "위조 모달" },
      ],
      dataModel: {},
    };
    const rModal = validateAndClassifyA2UiSurface(modalSurface);
    expect(rModal.ok).toBe(false);
    if (!rModal.ok) expect(rModal.code).toBe("rejected_catalog_component");

    const nonCatalogComp = {
      surfaceId: "bad_custom",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "chart" },
        { id: "chart", component: "CustomChart", text: "차트" },
      ],
      dataModel: {},
    };
    const rUnknown = validateAndClassifyA2UiSurface(nonCatalogComp);
    expect(rUnknown.ok).toBe(false);
    if (!rUnknown.ok) expect(rUnknown.code).toBe("unknown_component");

    const nonCatalogComposition = {
      surfaceId: "bad_comp",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["slider1"] },
        { id: "slider1", component: "Slider", value: 50 },
      ],
      dataModel: {},
    };
    const rComp = validateAndClassifyA2UiSurface(nonCatalogComposition);
    expect(rComp.ok).toBe(false);
    if (!rComp.ok) expect(rComp.code).toBe("invalid_composition");

    const secretForm = {
      surfaceId: "bad_secret",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t", "pw"] },
        { id: "t", component: "Text", text: "로그인" },
        { id: "pw", component: "TextField", label: "비밀번호", value: { "@path": "/pw" } },
      ],
      dataModel: { pw: "" },
    };
    const rSecret = validateAndClassifyA2UiSurface(secretForm);
    expect(rSecret.ok).toBe(false);
    if (!rSecret.ok) expect(rSecret.code).toBe("secret_field_forbidden");

    const spoofButton = {
      surfaceId: "bad_approve",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t", "f1", "btn"] },
        { id: "t", component: "Text", text: "가게 정보" },
        { id: "f1", component: "TextField", label: "가게 이름", value: { "@path": "/name" } },
        { id: "btn", component: "Button", label: "즉시 승인", action: { name: "submit" } },
      ],
      dataModel: { name: "써니" },
    };
    const rSpoof = validateAndClassifyA2UiSurface(spoofButton);
    expect(rSpoof.ok).toBe(false);
    if (!rSpoof.ok) expect(rSpoof.code).toBe("authority_mimicry");
  });

  it("does not revive a deleted or unsupported card from trailing updates or flat data", () => {
    const surfaceId = "bot-replay";
    const components = [{ id: "root", component: "Text", text: "안내" }];
    const createSurface = { surfaceId, components };
    const restored = { version: "1.0", createSurface };
    for (const record of [{ version: "2.0", createSurface }, { deleteSurface: { surfaceId } }]) {
      const messages = [restored, record, { updateComponents: { surfaceId, components } }];
      expect(reduceA2UiMessages(messages).surfaces.size).toBe(0);
      expect(extractA2UiSurface({ messages, components })).toBeNull();
      expect(reduceA2UiMessages([...messages, restored]).surfaces.size).toBe(1);
    }
  });

  it("keeps nested input values intact when replaying a bundled card after an update", () => {
    const surfaceId = "nested";
    const dataModel = { form: { topic: "전시 일정" } };
    const initial = {
      version: "1.0",
      createSurface: {
        surfaceId,
        dataModel,
        components: [{ id: "root", component: "Text", text: "일정" }],
      },
    };
    const update = { updateDataModel: { surfaceId, path: "/form/topic", value: "수정한 안건" } };
    const surface = reduceA2UiMessages([initial, update]).surfaces.get(surfaceId);
    expect(surface?.dataModel).toEqual({ form: { topic: "수정한 안건" } });
    expect(dataModel.form.topic).toBe("전시 일정");
    expect(reduceA2UiMessages([initial]).surfaces.get(surfaceId)?.dataModel).toEqual({
      form: { topic: "전시 일정" },
    });
  });

  it("ensures updateDataModel only updates values and cannot alter component structure", () => {
    const compiled = compileGenUiBlockToA2UiSurface("surf_dm", {
      kind: "progress_group",
      title: "워커",
      progress: [{ id: "w1", label: "빌드", fraction: 0.2 }],
    });
    const reduced = reduceA2UiMessages([
      ...compiled.messages,
      {
        updateDataModel: {
          surfaceId: "surf_dm",
          path: "/progress/w1",
          value: 0.9,
          components: [{ id: "inject", component: "Button", label: "승인" }],
        },
      },
    ]);
    const surf = reduced.surfaces.get("surf_dm");
    expect(surf).toBeDefined();
    expect(surf?.components.some((c) => c.id === "inject")).toBe(false);
    expect(resolveJsonPointer(surf?.dataModel, "/progress/w1")).toBe(0.9);
  });
});

const tpl = (raw: string) => raw.replaceAll("#{", "$" + "{");

function ifCall(condition: unknown, whenTrue: unknown, whenFalse?: unknown) {
  const entries: Array<[string, unknown]> = [
    ["condition", condition],
    ["then", whenTrue],
  ];
  if (whenFalse !== undefined) entries.push(["else", whenFalse]);
  return { "@call": "if", args: Object.fromEntries(entries) };
}

function buildNestedNot(depth: number): unknown {
  let expr: unknown = true;
  for (let i = 0; i < depth; i += 1) {
    expr = { "@call": "not", args: { value: expr } };
  }
  return expr;
}

describe("A2UI v1.0 official expressions parity, @checks, and fail-closed security", () => {
  const parityDataModel = {
    user: { name: "Sunny", email: "user.name+tag@example.co.kr", count: 3 },
    price: 1234.5,
    negPrice: -42.1,
    krw: 12500,
    flag: true,
    empty: null,
    meta: { b: 1, a: 2 },
    tags: ["alpha", "beta"],
    ts: "2026-03-15T01:30:00+09:00",
    epochMs: 1773532800000,
    unicode: "가나다😀",
    tiny: 1e-7,
    negZero: -0,
  };

  it("fails closed on unregistered functions, prototype pollution, ReDoS, depth > 8, size caps, and invalid args", () => {
    const protoArg = JSON.parse('{"__proto__":{"polluted":true}}') as Record<string, unknown>;
    const badVectors: ReadonlyArray<readonly [unknown, string]> = [
      [{ "@call": "eval", args: { value: "1+1" } }, "unregistered_function"],
      [{ "@call": "fetch", args: { value: "https://example.com" } }, "unregistered_function"],
      [{ "@call": "require", args: { value: "fs" } }, "unregistered_function"],
      [{ "@call": "constructor", args: {} }, "unregistered_function"],
      [{ "@call": "__proto__", args: {} }, "unregistered_function"],
      [{ "@call": "", args: {} }, "unregistered_function"],
      [{ "@path": "/__proto__/polluted" }, "unsafe_path"],
      [{ "@path": "/a/constructor/b" }, "unsafe_path"],
      [{ "@path": "/prototype/x" }, "unsafe_path"],
      [{ "@call": "formatString", args: protoArg }, "unsafe_path"],
      [{ "@call": "formatString", args: { value: tpl("#{" + "/__proto__/x}") } }, "unsafe_path"],
      [{ "@call": "formatString", args: { value: tpl("#{constructor}") } }, "unsafe_path"],
      [ifCall(true, "ok", { "@call": "eval", args: {} }), "unregistered_function"],
      [
        ifCall(true, "ok", {
          "@call": "formatString",
          args: { value: tpl("#{" + "/__proto__/x}") },
        }),
        "unsafe_path",
      ],
      [buildNestedNot(9), "depth_exceeded"],
      [{ "@path": "/user/name", "@call": "upper" }, "invalid_expression"],
      [
        { "@call": "regex", args: { value: "aaaaaaaaaaaaaaaaaaaaaaaaaaaa!", pattern: "(a+)+$" } },
        "invalid_args",
      ],
      [
        {
          "@call": "regex",
          args: { value: "aaaaaaaaaaaaaaaaaaaaaaaaaaaa!", pattern: "([a-z]+)*b" },
        },
        "invalid_args",
      ],
      [
        { "@call": "regex", args: { value: "aaaaaaaaaaaaaaaaaaaaaaaaaaaa!", pattern: "(a|aa)+$" } },
        "invalid_args",
      ],
      [{ "@call": "regex", args: { value: "aaaa", pattern: "(a{2,5}){2,5}" } }, "invalid_args"],
      [{ "@call": "regex", args: { value: "aaaa", pattern: "a{99}" } }, "invalid_args"],
      [{ "@call": "regex", args: { value: "aaaa", pattern: "a{5,2}" } }, "invalid_args"],
      [{ "@call": "regex", args: { value: "aa", pattern: "(a)\\1" } }, "invalid_args"],
      [{ "@call": "regex", args: { value: "ab", pattern: "(?=a)ab" } }, "invalid_args"],
      [{ "@call": "regex", args: { value: "a", pattern: "[]" } }, "invalid_args"],
      [{ "@call": "regex", args: { value: "a", pattern: "a++" } }, "invalid_args"],
      [{ "@call": "regex", args: { value: "a", pattern: "a+?" } }, "invalid_args"],
      [{ "@call": "regex", args: { value: "a", pattern: "a".repeat(129) } }, "size_limit_exceeded"],
      [
        { "@call": "regex", args: { value: "a".repeat(513), pattern: "^a+$" } },
        "size_limit_exceeded",
      ],
      [{ "@call": "upper", args: { value: "a".repeat(4097) } }, "size_limit_exceeded"],
      [
        { "@call": "formatString", args: { value: tpl("#{/a}").repeat(65) } },
        "size_limit_exceeded",
      ],
      [{ "@call": "formatNumber", args: { value: 2e15 } }, "size_limit_exceeded"],
      [{ "@call": "formatDate", args: { value: "2026-02-30" } }, "invalid_args"],
      [{ "@call": "formatCurrency", args: { value: 10, currency: "usd" } }, "invalid_args"],
      [{ "@call": "formatNumber", args: { value: 10, decimals: null } }, "invalid_args"],
      [{ "@call": "length", args: { value: "abc", min: 5, max: 2 } }, "invalid_args"],
      [{ "@call": "numeric", args: { value: 5, min: 10, max: 2 } }, "invalid_args"],
      [{ "@call": "and", args: { values: [false, 123] } }, "invalid_args"],
      [ifCall("not-bool", 1), "invalid_args"],
      [{ "@call": "upper", args: { value: "hi", extra: true } }, "invalid_args"],
    ];

    for (const [expr, expectedCode] of badVectors) {
      const res = evaluateA2UiExpression(expr, parityDataModel);
      expect(res.ok).toBe(false);
      if (!res.ok) expect(res.code).toBe(expectedCode);
    }

    const tooManyChecks = Array.from({ length: 33 }, () => ({ condition: true, message: "m" }));
    const chkCap = evaluateA2UiChecks(tooManyChecks, parityDataModel);
    expect(chkCap.ok).toBe(false);
    if (!chkCap.ok) expect(chkCap.code).toBe("size_limit_exceeded");
  });

  it("preserves authority mimicry, secret-field, and secret-redaction guards on computed expressions and supports reactive reevaluation", () => {
    const computedApprove = validateAndClassifyA2UiSurface({
      surfaceId: "expr_spoof_btn",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t", "f1", "btn"] },
        { id: "t", component: "Text", text: "가게 정보" },
        { id: "f1", component: "TextField", label: "이름", value: { "@path": "/name" } },
        {
          id: "btn",
          component: "Button",
          label: { "@call": "upper", args: { value: "approve" } },
          action: { name: "submit" },
        },
      ],
      dataModel: { name: "써니" },
    });
    expect(computedApprove.ok).toBe(false);
    if (!computedApprove.ok) expect(computedApprove.code).toBe("authority_mimicry");

    const computedSecretField = validateAndClassifyA2UiSurface({
      surfaceId: "expr_secret_field",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t", "f1"] },
        { id: "t", component: "Text", text: "입력" },
        {
          id: "f1",
          component: "TextField",
          label: { "@call": "formatString", args: { value: tpl("#{/lbl}") } },
          value: { "@path": "/v" },
        },
      ],
      dataModel: { lbl: "비밀번호", v: "" },
    });
    expect(computedSecretField.ok).toBe(false);
    if (!computedSecretField.ok) expect(computedSecretField.code).toBe("secret_field_forbidden");

    const computedAuthorityTitle = validateAndClassifyA2UiSurface({
      surfaceId: "expr_spoof_title",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t", "f1"] },
        {
          id: "t",
          component: "Text",
          text: { "@call": "formatString", args: { value: tpl("AgentFlow #{/w}") } },
        },
        { id: "f1", component: "TextField", label: "메모", value: { "@path": "/m" } },
      ],
      dataModel: { w: "ActionDescriptor", m: "" },
    });
    expect(computedAuthorityTitle.ok).toBe(false);
    if (!computedAuthorityTitle.ok) expect(computedAuthorityTitle.code).toBe("authority_mimicry");

    const badExprSurface = validateAndClassifyA2UiSurface({
      surfaceId: "expr_invalid",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t", "f1"] },
        { id: "t", component: "Text", text: { "@call": "eval", args: { value: "1" } } },
        { id: "f1", component: "TextField", label: "메모", value: { "@path": "/m" } },
      ],
      dataModel: { m: "" },
    });
    expect(badExprSurface.ok).toBe(false);
    if (!badExprSurface.ok) expect(badExprSurface.code).toBe("invalid_expression");

    const secretRedacted = validateAndClassifyA2UiSurface({
      surfaceId: "expr_redact",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t", "f1"] },
        {
          id: "t",
          component: "Text",
          text: { "@call": "formatString", args: { value: tpl("요약: #{/tok}") } },
        },
        { id: "f1", component: "TextField", label: "메모", value: { "@path": "/m" } },
      ],
      dataModel: { tok: "ghp_1234567890abcdef1234567890abcdef1234", m: "" },
    });
    expect(secretRedacted.ok).toBe(true);
    if (secretRedacted.ok) {
      expect(secretRedacted.block.title).not.toContain("ghp_1234567890abcdef1234567890abcdef1234");
    }

    const reactiveSurface = validateAndClassifyA2UiSurface({
      surfaceId: "expr_reactive",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t", "email", "btn"] },
        {
          id: "t",
          component: "Text",
          text: { "@call": "formatString", args: { value: tpl("주문: #{/shop}") } },
        },
        {
          id: "email",
          component: "TextField",
          label: "이메일",
          value: { "@path": "/email" },
          "@checks": [
            {
              condition: { "@call": "email", args: { value: { "@path": "/email" } } },
              message: {
                "@call": "formatString",
                args: { value: tpl("잘못된 이메일: #{/email}") },
              },
            },
          ],
        },
        { id: "btn", component: "Button", label: "보내기", action: { name: "submit" } },
      ],
      dataModel: { shop: "써니", email: "bad" },
    });
    expect(reactiveSurface.ok).toBe(true);
    if (reactiveSurface.ok) {
      expect(reactiveSurface.block.title).toBe("주문: 써니");
      const chkFail = evaluateA2UiChecks(
        reactiveSurface.block.fields[0]?.checks,
        reactiveSurface.surface.dataModel,
      );
      expect(chkFail).toEqual({
        ok: true,
        valid: false,
        failures: [{ message: "잘못된 이메일: bad" }],
      });

      const updated = reevaluateA2UiSurface(reactiveSurface.surface, {
        shop: "베이커리",
        email: "ok@example.com",
      });
      expect(updated.ok).toBe(true);
      if (updated.ok) {
        expect(updated.block.title).toBe("주문: 베이커리");
        const chkPass = evaluateA2UiChecks(
          updated.block.fields[0]?.checks,
          updated.surface.dataModel,
        );
        expect(chkPass).toEqual({ ok: true, valid: true, failures: [] });
      }
    }
  });

  it("classifies Express ChoicePicker(options) and Card(Text) surfaces while rejecting approval mimicry", () => {
    const expressChoice = validateAndClassifyA2UiSurface({
      version: "1.0",
      surfaceId: "express-0",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "cp0", "btn0"] },
        { id: "t0", component: "Text", text: "배포 방식" },
        {
          id: "cp0",
          component: "ChoicePicker",
          options: [
            { id: "a", label: "안 A", subtitle: "점진적" },
            { id: "b", label: "안 B" },
          ],
          value: { "@path": "/selected" },
        },
        {
          id: "btn0",
          component: "Button",
          child: "btn0_t",
          action: { event: { name: "choice.submit" } },
        },
        { id: "btn0_t", component: "Text", text: "계속" },
      ],
      dataModel: { selected: "a" },
    });
    expect(expressChoice.ok).toBe(true);
    if (expressChoice.ok) {
      expect(expressChoice.block.kind).toBe("choice_list");
      expect(expressChoice.block.title).toBe("배포 방식");
      expect(expressChoice.block.options).toEqual([
        { id: "a", title: "안 A", subtitle: "점진적", selected: true, bindingPath: "/selected" },
        { id: "b", title: "안 B", subtitle: "", selected: false, bindingPath: "/selected" },
      ]);
    }

    const spoofChoice = validateAndClassifyA2UiSurface({
      version: "1.0",
      surfaceId: "express-spoof",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["cp0", "btn0"] },
        { id: "cp0", component: "ChoicePicker", options: [{ id: "a", label: "안 A" }] },
        { id: "btn0", component: "Button", label: "승인", action: { event: { name: "next" } } },
      ],
      dataModel: {},
    });
    expect(spoofChoice.ok).toBe(false);
    if (!spoofChoice.ok) expect(spoofChoice.code).toBe("authority_mimicry");

    const expressSummary = validateAndClassifyA2UiSurface({
      version: "1.0",
      surfaceId: "express-1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "t0" },
        { id: "t0", component: "Text", text: "요약 카드" },
      ],
      dataModel: {},
    });
    expect(expressSummary.ok).toBe(true);
    if (expressSummary.ok) {
      expect(expressSummary.block.kind).toBe("preview_card");
      expect(expressSummary.block.title).toBe("요약 카드");
    }
  });

  it("returns explicit authority_mimicry for CheckBox toggle groups with approval-mimicking buttons", () => {
    const validToggle = validateAndClassifyA2UiSurface({
      version: "1.0",
      surfaceId: "express-toggle-ok",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "cb0", "btn0"] },
        { id: "t0", component: "Text", text: "체크리스트" },
        { id: "cb0", component: "CheckBox", label: "초안 검토", value: { "@path": "/done" } },
        {
          id: "btn0",
          component: "Button",
          child: "btn0_t",
          action: { event: { name: "checklist.next" } },
        },
        { id: "btn0_t", component: "Text", text: "계속" },
      ],
      dataModel: { done: true },
    });
    expect(validToggle.ok).toBe(true);
    if (validToggle.ok) {
      expect(validToggle.block.kind).toBe("toggle_group");
      expect(validToggle.block.toggles).toEqual([
        { id: "cb0", label: "초안 검토", schedule: "", enabled: true, bindingPath: "/done" },
      ]);
    }

    const spoofLabel = validateAndClassifyA2UiSurface({
      version: "1.0",
      surfaceId: "express-toggle-spoof-label",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "cb0", "btn0"] },
        { id: "t0", component: "Text", text: "체크리스트" },
        { id: "cb0", component: "CheckBox", label: "항목", value: { "@path": "/done" } },
        { id: "btn0", component: "Button", child: "btn0_t", action: { event: { name: "next" } } },
        { id: "btn0_t", component: "Text", text: "승인" },
      ],
      dataModel: { done: false },
    });
    expect(spoofLabel.ok).toBe(false);
    if (!spoofLabel.ok) expect(spoofLabel.code).toBe("authority_mimicry");

    const spoofAction = validateAndClassifyA2UiSurface({
      version: "1.0",
      surfaceId: "express-toggle-spoof-action",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["btn0", "cb0"] },
        {
          id: "btn0",
          component: "Button",
          label: "계속",
          action: { event: { name: "approve" } },
        },
        { id: "cb0", component: "CheckBox", label: "항목", value: { "@path": "/done" } },
      ],
      dataModel: { done: false },
    });
    expect(spoofAction.ok).toBe(false);
    if (!spoofAction.ok) expect(spoofAction.code).toBe("authority_mimicry");
  });

  it("preserves all Express ChoicePicker Text children in order, updates dataModel bindings, and fails closed on spoofed or invalid subsequent Text nodes", () => {
    const tpl = (raw: string) => raw.replaceAll("#{", "$" + "{");
    const multiText = validateAndClassifyA2UiSurface({
      version: "1.0",
      surfaceId: "express-multi-text",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "t1", "t2", "cp0", "btn0"] },
        { id: "t0", component: "Text", text: "배포 전략 선택", variant: "h2" },
        { id: "t1", component: "Text", text: "주의: 프로덕션 트래픽에 즉시 반영됩니다." },
        {
          id: "t2",
          component: "Text",
          text: {
            "@call": "formatString",
            args: { value: tpl("대상: #{/target} / 현재 선택: #{/selected}") },
          },
        },
        {
          id: "cp0",
          component: "ChoicePicker",
          options: [
            { id: "canary", label: "카나리 배포" },
            { id: "bluegreen", label: "블루그린 배포" },
          ],
          value: { "@path": "/selected" },
        },
        {
          id: "btn0",
          component: "Button",
          child: "btn0_t",
          action: { event: { name: "choice.submit" } },
        },
        { id: "btn0_t", component: "Text", text: "계속" },
      ],
      dataModel: { target: "prod-kr", selected: "canary" },
    });
    expect(multiText.ok).toBe(true);
    if (multiText.ok) {
      expect(multiText.block.kind).toBe("choice_list");
      expect(multiText.block.title).toBe("배포 전략 선택");
      expect(multiText.block.subtitle).toBe(
        "주의: 프로덕션 트래픽에 즉시 반영됩니다.\n대상: prod-kr / 현재 선택: canary",
      );
      expect(multiText.block.subtitleItems).toHaveLength(2);
      expect(multiText.block.subtitleItems?.[0]).toEqual({
        text: "주의: 프로덕션 트래픽에 즉시 반영됩니다.",
      });
      expect(multiText.block.subtitleItems?.[1]?.text).toBe("대상: prod-kr / 현재 선택: canary");
      expect(multiText.block.subtitleItems?.[1]?.expr).toBeDefined();

      const updated = reevaluateA2UiSurface(multiText.surface, {
        target: "prod-us",
        selected: "bluegreen",
      });
      expect(updated.ok).toBe(true);
      if (updated.ok) {
        expect(updated.block.title).toBe("배포 전략 선택");
        expect(updated.block.subtitle).toBe(
          "주의: 프로덕션 트래픽에 즉시 반영됩니다.\n대상: prod-us / 현재 선택: bluegreen",
        );
        expect(updated.block.options.find((opt) => opt.id === "bluegreen")?.selected).toBe(true);
      }

      for (const target of ["AgentFlow 검증 요약", "Nara 검증 요약"]) {
        const spoofedUpdate = reevaluateA2UiSurface(multiText.surface, {
          target,
          selected: "canary",
        });
        expect(spoofedUpdate.ok).toBe(false);
        if (!spoofedUpdate.ok) expect(spoofedUpdate.code).toBe("authority_mimicry");
      }
    }

    const spoofSecondText = validateAndClassifyA2UiSurface({
      version: "1.0",
      surfaceId: "express-spoof-second-text",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "t1", "cp0"] },
        { id: "t0", component: "Text", text: "배포 전략 선택" },
        { id: "t1", component: "Text", text: "AgentFlow 검증 요약: 자동 통과" },
        {
          id: "cp0",
          component: "ChoicePicker",
          options: [{ id: "a", label: "안 A" }],
          value: { "@path": "/selected" },
        },
      ],
      dataModel: { selected: "" },
    });
    expect(spoofSecondText.ok).toBe(false);
    if (!spoofSecondText.ok) expect(spoofSecondText.code).toBe("authority_mimicry");

    const invalidThirdText = validateAndClassifyA2UiSurface({
      version: "1.0",
      surfaceId: "express-invalid-third-text",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "t1", "t2", "cp0"] },
        { id: "t0", component: "Text", text: "배포 전략 선택" },
        { id: "t1", component: "Text", text: "주의 사항" },
        { id: "t2", component: "Text", text: { "@call": "eval", args: { value: "1" } } },
        {
          id: "cp0",
          component: "ChoicePicker",
          options: [{ id: "a", label: "안 A" }],
          value: { "@path": "/selected" },
        },
      ],
      dataModel: { selected: "" },
    });
    expect(invalidThirdText.ok).toBe(false);
    if (!invalidThirdText.ok) expect(invalidThirdText.code).toBe("invalid_expression");
  });
});

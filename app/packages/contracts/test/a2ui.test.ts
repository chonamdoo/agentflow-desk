import { describe, expect, it } from "vitest";
import {
  A2UI_ALLOWED_COMPONENTS,
  A2UI_REJECTED_CATALOG_COMPONENTS,
  A2UI_SPEC_VERSION,
  A2UiActionPayloadSchema,
  buildA2UiActionEvent,
  compileGenUiBlockToA2UiSurface,
  reduceA2UiMessages,
  resolveA2UiActionName,
  resolveJsonPointer,
  setJsonPointer,
  validateAndClassifyA2UiSurface,
} from "../src/a2ui";

describe("A2UI v1.0 finalized protocol & catalog contract", () => {
  it("locks spec version 1.0, 16 standard + ProgressBar allowed components, and rejects Tabs/Modal", () => {
    expect(A2UI_SPEC_VERSION).toBe("1.0");
    expect(A2UI_ALLOWED_COMPONENTS).toContain("ProgressBar");
    expect(A2UI_ALLOWED_COMPONENTS).toContain("ChoicePicker");
    expect(A2UI_ALLOWED_COMPONENTS).toContain("Video");
    expect(A2UI_REJECTED_CATALOG_COMPONENTS).toEqual(["Tabs", "Modal"]);
    expect(A2UI_ALLOWED_COMPONENTS).not.toContain("Tabs");
    expect(A2UI_ALLOWED_COMPONENTS).not.toContain("Modal");
  });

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

  it("compiles and round-trips all 6 AgentFlow GenUI compositions with JSON Pointer bindings", () => {
    const samples = [
      {
        kind: "form" as const,
        title: "가게 정보를 채워 주세요",
        submitLabel: "보내기",
        fields: [
          { id: "name", label: "가게 이름", value: "써니 베이커리", required: true },
          { id: "about", label: "소개", value: "매일 아침 굽는 빵" },
        ],
      },
      {
        kind: "choice_list" as const,
        title: "어느 저장소에 넣을까요?",
        options: [
          { id: "repo1", title: "agentflow", subtitle: "origin/main", selected: true },
          { id: "repo2", title: "agentflow-web", subtitle: "유휴", selected: false },
        ],
      },
      {
        kind: "table" as const,
        title: "경쟁사 가격",
        columns: ["가게", "크루아상"],
        rows: [
          ["A 베이커리", "4,500"],
          ["B 제과", "3,800"],
        ],
      },
      {
        kind: "preview_card" as const,
        title: "써니 베이커리",
        preview: {
          title: "써니 베이커리",
          subtitle: "매일 아침 굽는 빵",
          url: "https://sunnybakery.example",
          live: true,
        },
      },
      {
        kind: "toggle_group" as const,
        title: "내 루틴",
        toggles: [
          { id: "t1", label: "아침 브리핑", schedule: "평일 08:30", enabled: true },
          { id: "t2", label: "주간 보고", schedule: "매주 월 09:00", enabled: false },
        ],
      },
      {
        kind: "progress_group" as const,
        title: "워커 3명이 나눠 맡았습니다",
        progress: [
          { id: "p1", label: "소개 페이지", detail: "완료", fraction: 1 },
          { id: "p2", label: "상품 사진", detail: "6장 중 4장", fraction: 0.7 },
        ],
      },
    ];

    for (const sample of samples) {
      const compiled = compileGenUiBlockToA2UiSurface(`surf_${sample.kind}`, sample);
      expect(compiled.messages).toHaveLength(3);
      const validated = validateAndClassifyA2UiSurface(compiled.messages);
      expect(validated.ok, sample.kind).toBe(true);
      if (validated.ok) {
        expect(validated.block.kind).toBe(sample.kind);
      }
    }
  });

  it("supports out-of-order flat components, text progress fallback, and live Video preview", () => {
    const outOfOrderProgress = {
      surfaceId: "surf_progress_text",
      root: "root",
      kind: "progress_group",
      components: [
        { id: "row1", component: "Row", children: ["lbl1", "ratio1"] },
        { id: "root", component: "Card", child: "col" },
        { id: "ratio1", component: "Text", text: { "@path": "/ratio" } },
        { id: "col", component: "Column", children: ["title", "row1"] },
        { id: "title", component: "Text", text: "테스트 실행" },
        { id: "lbl1", component: "Text", text: "단위 테스트" },
      ],
      dataModel: { ratio: "3/6 통과" },
    };

    const result = validateAndClassifyA2UiSurface(outOfOrderProgress);
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.block.kind).toBe("progress_group");
      expect(result.block.progress[0]?.fraction).toBeCloseTo(0.5);
      expect(result.block.progress[0]?.textFallback).toBe(true);
    }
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

  it("supports both A2UI v1.0 action.name and action.event.name payload shapes", () => {
    const flat = A2UiActionPayloadSchema.parse({ name: "genui.submit", context: { a: "1" } });
    expect(resolveA2UiActionName(flat)).toBe("genui.submit");

    const nested = A2UiActionPayloadSchema.parse({
      event: { name: "genui.submit", context: { a: "1" } },
    });
    expect(resolveA2UiActionName(nested)).toBe("genui.submit");

    const built = buildA2UiActionEvent({
      name: "genui.submit",
      surfaceId: "surf_1",
      sourceComponentId: "submit_btn",
      context: { name: "써니" },
    });
    expect(built.action.name).toBe("genui.submit");
    expect(built.action.event?.name).toBe("genui.submit");
  });
});

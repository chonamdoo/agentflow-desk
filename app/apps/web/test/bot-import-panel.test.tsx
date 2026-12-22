import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { BotImportPanel } from "@/components/bots/bot-import-panel";
import { BotTemplatesModal } from "@/components/bots/bot-templates-modal";

const PROHIBITED_PRIMARY_UI_RE =
  /\b(?:L0|L1|L2|L3|Class\s+B|(?:Input)?Arbiter|SOUL\s+SHA-256|native_recipe_v2|Inert)\b/;

function makeCleanBundleResponse(agentSlug = "research-desk", title = "리서치 데스크") {
  return {
    ok: true,
    result: {
      ok: true,
      intentId: `intent-${agentSlug}`,
      packId: agentSlug,
      packVersion: 1,
      bundleSha256: "a".repeat(64),
      previewSha256: "b".repeat(64),
      policyEpoch: 2,
      titleKo: title,
      summaryKo: "안전하게 가져온 요약",
      autonomyLevel: 0,
      routinesPaused: true,
      scriptsInert: true,
      warnings: [],
    },
    installPreview: {
      intentId: `intent-${agentSlug}`,
      ownerId: "owner-1",
      format: "openbot_yaml_v1",
      importerVersion: 1,
      bundleSha256: "a".repeat(64),
      previewSha256: "b".repeat(64),
      packSha256: "c".repeat(64),
      pack: {
        schema: "afdesk.scenario-pack",
        version: 1,
        packId: agentSlug,
        packVersion: 1,
        title,
        summary: "안전하게 가져온 요약",
        category: "custom",
        domain: "custom",
        executionProfile: "standard",
        instructionsMd: "외부 지침 본문 (미실행 텍스트)",
        setupNoteMd: "",
        sampleOutputMd: "",
        skills: [],
        routines: [],
        connectorSlots: [],
        requestedCapabilities: [],
        deliverables: [
          {
            deliverableId: "out_1",
            type: "research_report",
            required: true,
            signoffRequired: false,
          },
        ],
        pinnedLanEndpoints: [],
        autonomyLevel: 0,
        providerBinding: null,
        enabledCapabilities: [],
        execTier: 1,
      },
      hasBlockers: false,
      findings: [{ code: "secret_shape_removed", severity: "removed", locator: "mcp.env.KEY" }],
      lossReport: {
        droppedKeys: [],
        droppedMultiAgentTopology: true,
        droppedRooms: [],
        droppedChiefOfStaff: false,
        droppedRequiredApps: [],
        splitAgentPreviews: [
          { agentSlug: "research-desk", title: "리서치 데스크", summary: "조사 봇" },
          { agentSlug: "expense-review", title: "지출 검토", summary: "규정 검토" },
        ],
      },
      mcpSlotMappings: [
        {
          slot: "docs_drive",
          sourceRef: "google-drive/search_files",
          marketplaceId: "mcp-google-drive",
          displayName: "Google Drive",
          vaultHandles: [],
          requiresSetup: true,
        },
      ],
      expiresAt: Date.now() + 60_000,
      forced: {
        autonomyLevel: 0,
        providerBinding: null,
        enabledCapabilities: [],
        routinesPaused: true,
        scriptsInert: true,
      },
    },
    files: [{ relPath: "agents.yaml", contentUtf8: "agents: []" }],
  };
}

describe("BP-3: BotImportPanel", () => {
  it("disables approve CTA on blocker finding, separates authority vs dashed untrusted prose, and hides forbidden UI tokens", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          ok: false,
          code: "invalid_pack",
          messageKo: "보안 검사에서 차단 항목이 발견되어 가져올 수 없습니다.",
          blockers: [
            "prompt_injection_approval_bypass: instructionsMd#ignore_previous_instructions",
          ],
          installPreview: {
            intentId: "intent-blocked",
            ownerId: "owner-1",
            format: "bot_markdown_v1",
            importerVersion: 1,
            bundleSha256: "a".repeat(64),
            previewSha256: "b".repeat(64),
            packSha256: null,
            pack: null,
            hasBlockers: true,
            findings: [
              {
                code: "prompt_injection_approval_bypass",
                severity: "blocker",
                locator: "instructionsMd#ignore_previous_instructions",
              },
            ],
            lossReport: {
              droppedKeys: [],
              droppedMultiAgentTopology: false,
              droppedRooms: [],
              droppedChiefOfStaff: false,
              droppedRequiredApps: [],
              splitAgentPreviews: [],
            },
            expiresAt: Date.now() + 60_000,
            forced: {
              autonomyLevel: 0,
              providerBinding: null,
              enabledCapabilities: [],
              routinesPaused: true,
              scriptsInert: true,
            },
          },
        }),
        { status: 400, headers: { "content-type": "application/json" } },
      ),
    );

    try {
      const { container } = render(<BotImportPanel open onClose={() => {}} />);
      fireEvent.change(screen.getByLabelText("링크 URL"), {
        target: { value: "https://example.com/evil.md" },
      });
      fireEvent.click(screen.getByRole("button", { name: "안전 미리보기" }));

      const blockerList = await screen.findByTestId("import-blocker-alerts");
      expect(blockerList.textContent).toContain("prompt_injection_approval_bypass");
      const approveBtn = screen.getByTestId("import-approve-btn") as HTMLButtonElement;
      expect(approveBtn.disabled).toBe(true);
      expect(container.textContent ?? "").not.toMatch(PROHIBITED_PRIMARY_UI_RE);
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("supports bundle paste preview, multi-bot picker, authority/untrusted separation, and 2-step approve commit", async () => {
    const onCommitted = vi.fn();
    const onClose = vi.fn();
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = String(input);
      if (url.includes("/api/bots/import/bundle/preview")) {
        const body = JSON.parse(String(init?.body ?? "{}")) as { selectedAgentSlug?: string };
        const slug = body.selectedAgentSlug ?? "research-desk";
        return new Response(
          JSON.stringify(
            makeCleanBundleResponse(
              slug,
              slug === "expense-review" ? "지출 검토" : "리서치 데스크",
            ),
          ),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/bots/packs/install-approvals") && !url.includes("/approve")) {
        return new Response(JSON.stringify({ approval: { approvalId: "appr-import-1" } }), {
          status: 201,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/approve")) {
        return new Response(JSON.stringify({ approved: true }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/bots/packs/commit")) {
        return new Response(JSON.stringify({ status: "created", botId: "bot-imported-9" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response("{}", { status: 404 });
    });

    try {
      const { container } = render(
        <BotImportPanel open onCommitted={onCommitted} onClose={onClose} />,
      );
      const link = screen.getByTestId("import-source-link-tab");
      const bundle = screen.getByTestId("import-source-bundle-tab");
      expect(link.getAttribute("aria-pressed")).toBe("true");
      expect(bundle.getAttribute("aria-pressed")).toBe("false");
      fireEvent.click(bundle);
      expect(link.getAttribute("aria-pressed")).toBe("false");
      expect(bundle.getAttribute("aria-pressed")).toBe("true");
      fireEvent.change(screen.getByLabelText("봇 설정 붙여넣기"), {
        target: { value: "agents:\n  - id: research-desk\n    name: Research Desk" },
      });
      fireEvent.click(screen.getByRole("button", { name: "안전 미리보기" }));

      await screen.findByTestId("import-authority-summary");
      expect(screen.getByTestId("import-authority-summary").textContent).toContain("권한 0개 활성");
      expect(screen.getByTestId("import-authority-summary").textContent).toContain(
        "제거된 비밀 항목: 1건",
      );
      expect(screen.getByTestId("import-untrusted-prose").textContent).toContain("외부 지침 본문");
      expect(screen.getByTestId("openbot-split-agent-picker")).toBeTruthy();

      fireEvent.click(screen.getByTestId("split-agent-expense-review"));
      await waitFor(() => {
        expect(screen.getByTestId("import-authority-summary").textContent).toContain("지출 검토");
      });

      const approveBtn = screen.getByTestId("import-approve-btn") as HTMLButtonElement;
      expect(approveBtn.disabled).toBe(false);
      fireEvent.click(approveBtn);

      await waitFor(() => {
        expect(onCommitted).toHaveBeenCalledWith("bot-imported-9");
        expect(onClose).toHaveBeenCalledTimes(1);
      });
      expect(container.textContent ?? "").not.toMatch(PROHIBITED_PRIMARY_UI_RE);
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("clears a successful link preview after reject and reopen inside the same modal without installing", async () => {
    const onClose = vi.fn();
    const onPreviewReady = vi.fn();
    const { result, installPreview, files } = makeCleanBundleResponse();
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      if (String(input).includes("/api/bots/templates/link/preview")) {
        return new Response(JSON.stringify({ ...result, installPreview, files }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response("{}", { status: 404 });
    });

    try {
      render(
        <BotTemplatesModal
          open
          data={{ categories: [{ id: "all", labelKo: "전체", count: 0 }], templates: [] }}
          onClose={onClose}
          onOpenBlankBot={() => {}}
          onPreviewReady={onPreviewReady}
        />,
      );
      const modal = screen.getByTestId("bot-templates-modal");
      fireEvent.click(screen.getByTestId("templates-from-link-toggle"));
      fireEvent.change(screen.getByLabelText("링크 URL"), {
        target: { value: "https://example.com/agents.yaml" },
      });
      fireEvent.change(screen.getByLabelText("선택적 무결성 해시"), {
        target: { value: "a".repeat(64) },
      });
      fireEvent.click(screen.getByRole("button", { name: "안전 미리보기" }));

      const summary = await screen.findByTestId("import-authority-summary");
      expect(summary.textContent).toContain("리서치 데스크");
      expect(summary.textContent).toContain("권한 0개 활성");
      expect(screen.getByTestId("import-untrusted-prose").textContent).toContain("외부 지침 본문");
      expect((screen.getByTestId("import-approve-btn") as HTMLButtonElement).disabled).toBe(false);
      const panelText = screen.getByTestId("bot-import-panel").textContent ?? "";
      expect(panelText).not.toContain("SHA-256");
      expect(panelText).not.toMatch(PROHIBITED_PRIMARY_UI_RE);

      fireEvent.click(screen.getByRole("button", { name: "거절" }));
      expect(screen.queryByTestId("bot-import-panel")).toBeNull();
      expect(screen.getByTestId("bot-templates-modal")).toBe(modal);

      fireEvent.click(screen.getByTestId("templates-from-link-toggle"));
      expect(screen.getByTestId("bot-templates-modal")).toBe(modal);
      expect((screen.getByLabelText("링크 URL") as HTMLInputElement).value).toBe("");
      expect((screen.getByLabelText("선택적 무결성 해시") as HTMLInputElement).value).toBe("");
      expect(screen.queryByRole("alert")).toBeNull();
      expect(screen.queryByTestId("import-authority-summary")).toBeNull();
      expect(screen.queryByTestId("import-untrusted-prose")).toBeNull();
      expect(screen.queryByTestId("openbot-split-agent-picker")).toBeNull();
      expect(screen.queryByTestId("import-approve-btn")).toBeNull();

      const postedPaths = fetchSpy.mock.calls
        .filter(([, init]) => init?.method === "POST")
        .map(([input]) => new URL(String(input), "http://localhost").pathname);
      expect(postedPaths).toEqual(["/api/bots/templates/link/preview"]);
      expect(onPreviewReady).not.toHaveBeenCalled();
      expect(onClose).not.toHaveBeenCalled();
    } finally {
      fetchSpy.mockRestore();
    }
  });
});

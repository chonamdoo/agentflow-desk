import { fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { decideOncallReproRun } from "@/components/health-studio";
import { describeStudioError } from "@/components/health-studio/health-studio-api";
import { McpMarketplaceView } from "@/components/mcp-marketplace/McpMarketplaceView";
import { SelfImprovementSection } from "@/components/project/self-improvement";
import { BotBackupsSettings } from "@/components/settings/bot-backups";
import { formatProviderAccountMutationError } from "@/components/settings/provider-accounts";
import { ImageSettings } from "@/components/settings/sections-images";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { translate } from "@/lib/i18n";
import { describeRequestError } from "@/lib/request-error";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const DEVICE = "This endpoint is not permitted for this mobile session.";
const PLAIN = "연결된 기기에서는 할 수 없는 작업입니다.";
const ORIGIN = "http://127.0.0.1:1";
const t = (key: Parameters<typeof translate>[1]) => translate("en", key);

function serve(status: number, code: string, message: string) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const response = new Response(JSON.stringify({ error: { code, message } }), { status });
      Object.defineProperty(response, "url", { value: new URL(input, ORIGIN).href });
      return response;
    }),
  );
}
const real = () => createHttpClient(ORIGIN);
const caught = (request: Promise<unknown>) =>
  request.then(
    () => {
      throw new Error("The request was not refused");
    },
    (error: unknown) => error,
  );

async function expectPlainRefusal() {
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain(PLAIN);
  expect(alert.textContent).not.toContain("Try again");
  expect(alert.textContent).not.toContain("(forbidden)");
}

beforeEach(() => {
  useLocaleStore.setState({ language: "en" });
  useConnectionStore.setState({ viewOnly: false });
  serve(403, "forbidden", DEVICE);
});
afterEach(() => vi.unstubAllGlobals());

describe("a refusal of this device on the screens that send requests", () => {
  it("server data backups: says why and offers no retry", async () => {
    const client = createMockClient();
    Object.assign(client, { botBackups: real().botBackups });
    renderWithClient(<BotBackupsSettings />, client);
    await expectPlainRefusal();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Back up now" }));
    await expectPlainRefusal();
    expect(useConnectionStore.getState().viewOnly).toBe(false);
  });

  it("remote MCP list", async () => {
    const client = createMockClient();
    client.mcpMarketplace.refreshRemote = real().mcpMarketplace.refreshRemote;
    renderWithClient(<McpMarketplaceView />, client);
    fireEvent.click(await screen.findByRole("button", { name: "Load a remote list" }));
    fireEvent.change(screen.getByLabelText("List address"), {
      target: { value: "https://registry.example.com/list.json" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    await expectPlainRefusal();
    expect(useConnectionStore.getState().viewOnly).toBe(false);
  });

  it("image test", async () => {
    const client = createMockClient();
    Object.assign(client, { images: { ...client.images, test: real().images.test } });
    renderWithClient(<ImageSettings />, client);
    fireEvent.click(await screen.findByRole("button", { name: "Generate a test image" }));
    await expectPlainRefusal();
    expect(useConnectionStore.getState().viewOnly).toBe(true);
  });

  it("self-improvement", async () => {
    const client = createMockClient();
    Object.assign(client, {
      selfImprovement: {
        ...client.selfImprovement,
        get: async () => ({
          settings: { enabled: true, captureReviewLessons: false },
          proposals: [],
          lessons: [],
        }),
        refresh: real().selfImprovement.refresh,
      },
    });
    renderWithClient(<SelfImprovementSection projectId="proj-1" />, client);
    fireEvent.click(await screen.findByRole("button", { name: "Gather again" }));
    await expectPlainRefusal();
    expect(useConnectionStore.getState().viewOnly).toBe(true);
  });

  it("provider account order", async () => {
    const error = await caught(real().providerAccounts.reorder(["a", "b"]));
    expect(formatProviderAccountMutationError(error, "Could not reorder.")).toBe(PLAIN);
    expect(useConnectionStore.getState().viewOnly).toBe(false);
  });

  it("incident draft and diagnostic forwarding", async () => {
    const error = await caught(real().incidents.forwardDiagnostic({ diagnosticDraftId: "d" }));
    expect(describeRequestError(error, t)).toBe(PLAIN);
    expect(useConnectionStore.getState().viewOnly).toBe(true);
  });

  it("on-call reproduction and health studio", async () => {
    const error = await caught(decideOncallReproRun("repro-1", "approve"));
    expect(describeStudioError(error, t)).toBe(PLAIN);
    expect(useConnectionStore.getState().viewOnly).toBe(false);
  });
});

describe("every other error keeps its sentence", () => {
  const retry = () => `${t("request.failed")} (boom)`;

  it.each([
    [500, "boom", "The server failed"],
    [504, "boom", "Timed out"],
    [403, "boom", DEVICE],
  ])("%s %s", async (status, code, message) => {
    serve(status, code, message);
    const error = await caught(real().images.test({}));
    expect(describeRequestError(error, t)).toBe(retry());
  });

  it("a forbidden that is not about this device", async () => {
    serve(403, "forbidden", "This endpoint is not permitted for a qa:node session.");
    const error = await caught(real().images.test({}));
    expect(describeRequestError(error, t)).toBe(`${t("request.failed")} (forbidden)`);
    expect(describeStudioError(error, t)).toBe(t("studio.err.forbidden"));
    expect(formatProviderAccountMutationError(error, "Could not reorder.")).toBe(
      t("providers.err.forbidden"),
    );
  });

  it("an owner-only refusal", async () => {
    serve(403, "owner_required", "Owner only");
    const error = await caught(real().images.test({}));
    expect(describeRequestError(error, t)).toBe(t("request.ownerOnly"));
  });
});

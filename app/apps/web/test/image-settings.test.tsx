import type { ImageEnginesResponse } from "@codeden/contracts";
import { ImageEnginesResponse as ImageEnginesSchema } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ImageSettings } from "@/components/settings/sections-images";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const engine = (id: string, label: string) => ({
  id,
  label,
  available: true,
  requiresApiKey: true,
  referenceImages: false,
  exactSize: false,
  defaultModel: `${id}-model`,
});

const ENGINES: ImageEnginesResponse = {
  engines: [engine("gemini", "Server label G"), engine("unseen-engine", "Unseen Engine")],
  active: { engine: "unseen-engine" },
  usage: { date: "2026-12-03", total: 4, byProject: {} },
  dailyCap: 20,
};

function setup(overrides: object = {}) {
  const client = createMockClient();
  const engines = vi.fn(async () => ImageEnginesSchema.parse(ENGINES));
  const baseUpdate = client.updateSettings.bind(client);
  const updateSettings = vi.fn(baseUpdate);
  Object.assign(client, {
    images: { ...client.images, engines, ...overrides },
    updateSettings,
  });
  renderWithClient(<ImageSettings />, client);
  return { engines, updateSettings };
}

describe("image generation settings", () => {
  it("shows an engine this client has never seen with the server's label", async () => {
    setup();
    expect(await screen.findByText("Unseen Engine")).toBeTruthy();
    expect(screen.getByText("The test uses Unseen Engine.")).toBeTruthy();
  });

  it("says agents have no image tool and saves the size and quality", async () => {
    const { updateSettings } = setup();
    await screen.findByText("Unseen Engine");
    expect(screen.getByText(/Agents don't have an image tool/)).toBeTruthy();
    expect(document.body.textContent).not.toContain("generate_image");
    fireEvent.click(screen.getByRole("button", { name: "Landscape" }));
    fireEvent.click(screen.getByRole("button", { name: "High" }));
    await waitFor(() =>
      expect(updateSettings.mock.calls).toEqual([
        [{ imageGeneration: { defaultSize: "1536x1024" } }],
        [{ imageGeneration: { quality: "high" } }],
      ]),
    );
  });

  const pressedQuality = () =>
    ["Auto", "Low", "Medium", "High"].filter(
      (name) => screen.getByRole("button", { name }).getAttribute("aria-pressed") === "true",
    );

  it("shows low quality when none is saved", async () => {
    const { updateSettings } = setup();
    await screen.findByText("Unseen Engine");
    await waitFor(() => expect(pressedQuality()).toEqual(["Low"]));
    expect(updateSettings).not.toHaveBeenCalled();
  });

  it("warns next to the quality choice that raising it can cost more", async () => {
    useLocaleStore.getState().setLanguage("ko");
    try {
      setup();
      expect(await screen.findByText(/^품질을 올리면 요금이 더 들 수 있어요\./)).toBeTruthy();
    } finally {
      useLocaleStore.getState().setLanguage("en");
    }
  });

  it.each([
    ["auto", "Auto"],
    ["high", "High"],
  ] as const)("shows the saved %s quality", async (quality, label) => {
    const client = createMockClient();
    await client.updateSettings({ imageGeneration: { quality } });
    Object.assign(client, {
      images: { ...client.images, engines: async () => ImageEnginesSchema.parse(ENGINES) },
    });
    renderWithClient(<ImageSettings />, client);
    await screen.findByText("Unseen Engine");
    await waitFor(() => expect(pressedQuality()).toEqual([label]));
  });

  it("offers the server's engines and saves the choice once", async () => {
    const { updateSettings } = setup();
    await screen.findByText("Unseen Engine");
    const trigger = screen.getByRole("combobox", { name: "Global image engine" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    const option = await screen.findByRole("option", { name: "Server label G" });
    expect(screen.getAllByRole("option").map((item) => item.textContent)).toEqual([
      "Auto",
      "Server label G",
      "Unseen Engine (this version can't save it)",
      "None (turn off)",
    ]);
    const unseen = screen.getByRole("option", { name: /Unseen Engine/ });
    expect(unseen.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(unseen);
    expect(updateSettings).not.toHaveBeenCalled();
    fireEvent.keyDown(option, { key: "Enter" });
    await waitFor(() =>
      expect(updateSettings).toHaveBeenCalledExactlyOnceWith({
        imageGeneration: { engine: "gemini" },
      }),
    );
  });

  it("explains a failed check and recovers on retry", async () => {
    const engines = vi
      .fn(async () => ENGINES)
      .mockRejectedValueOnce(new ApiRequestError(0, "network", "raw"));
    setup({ engines });
    expect((await screen.findByRole("alert")).textContent).toContain("Couldn't reach the server");
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Unseen Engine")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  const refused = (code: string) => async () => ({
    ok: false,
    engine: null,
    durationMs: 1,
    error: { code, message: "raw server text" },
  });

  it.each([
    ["an answer", refused("daily_cap_exceeded"), "Today's image limit is used up."],
    [
      "an answer",
      refused("unseen_code"),
      "The request didn't go through. Try again. (unseen_code)",
    ],
    [
      "an error",
      async () => {
        throw new ApiRequestError(500, "unseen_code", "raw server text");
      },
      "The request didn't go through. Try again. (unseen_code)",
    ],
  ])("shows why the test image was refused in %s", async (_kind, reply, text) => {
    const test = vi.fn(reply);
    setup({ test });
    fireEvent.click(await screen.findByRole("button", { name: "Generate a test image" }));
    expect((await screen.findByRole("alert")).textContent).toBe(`The test image failed. ${text}`);
    expect(test).toHaveBeenCalledOnce();
  });
});

import type { ImageEnginesResponse } from "@codeden/contracts";
import { ImageEnginesResponse as ImageEnginesSchema } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ImageSettings } from "@/components/settings/sections-images";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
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
  const updateSettings = vi.fn(async () => {});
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

  it("says agents have no image tool and shows no control the server ignores", async () => {
    setup();
    await screen.findByText("Unseen Engine");
    expect(screen.getByText(/Agents don't have an image tool/)).toBeTruthy();
    expect(document.body.textContent).not.toContain("generate_image");
    expect(screen.queryByText(/quality/i)).toBeNull();
    expect(screen.queryByText(/default size/i)).toBeNull();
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
      "None (turn off)",
    ]);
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

  it("shows why the test image was refused", async () => {
    const test = vi.fn(async () => {
      throw new ApiRequestError(429, "daily_cap", "Daily cap reached");
    });
    setup({ test });
    fireEvent.click(await screen.findByRole("button", { name: "Generate a test image" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Daily cap reached");
    expect(test).toHaveBeenCalledOnce();
  });
});

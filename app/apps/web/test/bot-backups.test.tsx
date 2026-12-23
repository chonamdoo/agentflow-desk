import type { BotBackup } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { BotBackupsSettings } from "@/components/settings/bot-backups";
import { ApiRequestError } from "@/lib/api";
import { httpBotBackupsApi } from "@/lib/api/bot-backups-api";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const GOOD: BotBackup = {
  backupId: "2",
  fileName: `backup-${"9".repeat(90)}.db`,
  byteLen: 2048,
  modifiedAt: 1_800_000_000_000,
  ok: true,
};
const DAMAGED: BotBackup = { ...GOOD, backupId: "1", fileName: "backup-1.db", ok: false };

function setup(overrides: Partial<ReturnType<typeof createMockClient>["botBackups"]> = {}) {
  const client = createMockClient();
  const botBackups = {
    list: vi.fn(async () => ({ backups: [GOOD, DAMAGED] })),
    create: vi.fn(async () => GOOD),
    checkRestore: vi.fn(async () => {}),
    ...overrides,
  };
  Object.assign(client, { botBackups });
  renderWithClient(<BotBackupsSettings />, client);
  return botBackups;
}

const restoreButton = () => screen.findByRole("button", { name: `Restore ${GOOD.fileName}` });

describe("server data backups", () => {
  it("backs up once and reads the list again", async () => {
    const list = vi.fn(async () => ({ backups: [GOOD] })).mockResolvedValueOnce({ backups: [] });
    const api = setup({ list });
    expect(await screen.findByText("No backups yet.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Back up now" }));
    expect(await screen.findByText(GOOD.fileName)).toBeTruthy();
    expect(api.create).toHaveBeenCalledOnce();
    expect(list).toHaveBeenCalledTimes(2);
  });

  it("asks before it checks, and shows the command without claiming a restore", async () => {
    const api = setup();
    fireEvent.click(await restoreButton());
    const dialog = screen.getByRole("alertdialog");
    for (const effect of [
      "Everything saved after this backup is lost, for all bots, conversations, and sessions.",
      "All routines are paused.",
      "Approvals still waiting are canceled.",
      "If the emergency stop is on, now or in the backup, it stays on.",
    ]) {
      expect(within(dialog).getByText(effect)).toBeTruthy();
    }
    expect(api.checkRestore).not.toHaveBeenCalled();
    expect(screen.queryByTestId("backup-restore-command")).toBeNull();

    fireEvent.click(within(dialog).getByRole("button", { name: "Check and show the command" }));
    expect((await screen.findByTestId("backup-restore-command")).textContent).toBe(
      `af-desk-host host restore --backup ${GOOD.fileName}`,
    );
    expect(within(dialog).getByText("Nothing has been restored yet")).toBeTruthy();
    expect(api.checkRestore).toHaveBeenCalledExactlyOnceWith(GOOD.fileName);
  });

  it("does not check anything when the owner cancels", async () => {
    const api = setup();
    fireEvent.click(await restoreButton());
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.checkRestore).not.toHaveBeenCalled();
  });

  it("offers no restore for a damaged backup", async () => {
    setup();
    await restoreButton();
    expect(screen.getByText("Damaged")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Restore backup-1.db" })).toBeNull();
  });

  it("explains a refusal and hides the command", async () => {
    setup({
      checkRestore: vi.fn(async () => {
        throw new ApiRequestError(403, "local_confirmation_required", "raw");
      }),
    });
    fireEvent.click(await restoreButton());
    fireEvent.click(screen.getByRole("button", { name: "Check and show the command" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Only the owner");
    expect(screen.queryByTestId("backup-restore-command")).toBeNull();
  });

  it("says the server is unreachable instead of showing an empty list, and recovers", async () => {
    setup({
      list: vi
        .fn(async () => ({ backups: [GOOD] }))
        .mockRejectedValueOnce(new ApiRequestError(0, "network", "raw")),
    });
    expect((await screen.findByRole("alert")).textContent).toContain("Couldn't reach the server");
    expect(screen.queryByText("No backups yet.")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(GOOD.fileName)).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("restore check over HTTP", () => {
  const api = (post: Fetcher["post"]) => httpBotBackupsApi({ post } as Fetcher);

  it("accepts only the offline answer", async () => {
    const offline = vi.fn(async () => {
      throw new ApiRequestError(409, "offline_restore_required", "stop the server");
    });
    await expect(api(offline).checkRestore("backup-1.db")).resolves.toBeUndefined();
    expect(offline.mock.calls[0]?.slice(0, 2)).toEqual([
      "/bots/backups/restore",
      { fileName: "backup-1.db" },
    ]);
    const missing = async () => {
      throw new ApiRequestError(404, "backup_not_found", "missing");
    };
    await expect(api(missing).checkRestore("backup-1.db")).rejects.toMatchObject({
      code: "backup_not_found",
    });
    await expect(api(async () => ({}) as never).checkRestore("backup-1.db")).rejects.toThrow();
  });
});

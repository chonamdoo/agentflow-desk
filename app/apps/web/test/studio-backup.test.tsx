import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { StudioBackupDialog } from "@/components/studios/studio-backup-dialog";
import { ApiRequestError } from "@/lib/api/http";
import type { StudioBackupManifest } from "@/lib/api/studios-wire";

function makeValidManifest(): StudioBackupManifest {
  return {
    schema: 1,
    kind: "agentflow.studio.backup_manifest",
    scopeStudioId: "studio-1",
    createdAt: "2026-12-21T12:00:00.000Z",
    fileCount: 1,
    totalBytes: 2,
    files: [
      {
        relativePath: "catalog.json",
        sizeBytes: 2,
        sha256: "a".repeat(64),
        contentBase64: "e30=",
      },
    ],
    manifestSha256: "b".repeat(64),
  };
}

function makeJsonFile(name: string, content: string): File {
  const file = new File([content], name, { type: "application/json" });
  Object.defineProperty(file, "text", {
    value: async () => content,
  });
  return file;
}

function renderWithQuery(ui: ReactNode) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const result = render(<QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>);
  return {
    ...result,
    rerenderWithQuery: (nextUi: ReactNode) =>
      result.rerender(<QueryClientProvider client={queryClient}>{nextUi}</QueryClientProvider>),
  };
}

describe("StudioBackupDialog", () => {
  it("loads backup inventory, verifies valid manifest, and resets state on close", async () => {
    const getStudioBackupManifest = vi.fn().mockResolvedValue({
      bundle: {
        studios: [{ id: "studio-1" }, { id: "studio-2" }],
        generatedAt: "2026-12-21T12:00:00.000Z",
      },
    });
    const verifyStudioBackup = vi.fn().mockResolvedValue({
      httpStatus: 200,
      verification: {
        valid: true,
        errors: [],
        verifiedFileCount: 1,
        totalBytes: 2,
        manifestSha256: "b".repeat(64),
      },
    });

    const { rerenderWithQuery } = renderWithQuery(
      <StudioBackupDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ getStudioBackupManifest, verifyStudioBackup }}
        canVerifyBackup
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-backup-manifest-count")).toBeTruthy();
    });

    const input = screen.getByTestId("studio-backup-file-input") as HTMLInputElement;
    const validFile = makeJsonFile("backup.json", JSON.stringify(makeValidManifest()));
    fireEvent.change(input, { target: { files: [validFile] } });

    await waitFor(() => {
      expect(
        (screen.getByTestId("studio-backup-verify-submit") as HTMLButtonElement).disabled,
      ).toBe(false);
    });

    fireEvent.click(screen.getByTestId("studio-backup-verify-submit"));
    await waitFor(() => {
      expect(screen.getByTestId("studio-backup-verify-valid")).toBeTruthy();
    });
    expect(verifyStudioBackup).toHaveBeenCalledTimes(1);

    rerenderWithQuery(
      <StudioBackupDialog
        open={false}
        onOpenChange={() => {}}
        studiosApi={{ getStudioBackupManifest, verifyStudioBackup }}
        canVerifyBackup
      />,
    );
    rerenderWithQuery(
      <StudioBackupDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ getStudioBackupManifest, verifyStudioBackup }}
        canVerifyBackup
      />,
    );

    expect(screen.queryByTestId("studio-backup-verify-valid")).toBeNull();
    expect(screen.queryByTestId("studio-backup-selected-file")).toBeNull();
  });

  it("blocks oversized files, path escape manifests, and displays multi-error 422 and 413 responses", async () => {
    const getStudioBackupManifest = vi.fn().mockResolvedValue({
      bundle: { studios: [], generatedAt: "2026-12-21T12:00:00.000Z" },
    });
    const verifyStudioBackup = vi
      .fn()
      .mockResolvedValueOnce({
        httpStatus: 422,
        verification: {
          valid: false,
          errors: [
            {
              code: "file_sha256_mismatch",
              relativePath: "catalog.json",
              message: "file hash mismatch",
            },
            {
              code: "manifest_sha256_mismatch",
              message: "manifest hash mismatch",
            },
          ],
          verifiedFileCount: 0,
          totalBytes: 2,
          manifestSha256: "b".repeat(64),
        },
      })
      .mockRejectedValueOnce(new ApiRequestError(413, "payload_too_large", "Too large"));

    renderWithQuery(
      <StudioBackupDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ getStudioBackupManifest, verifyStudioBackup }}
        canVerifyBackup
      />,
    );

    const input = screen.getByTestId("studio-backup-file-input");

    const hugeFile = makeJsonFile("huge.json", "x".repeat(1024 * 1024 + 10));
    fireEvent.change(input, { target: { files: [hugeFile] } });
    await waitFor(() => {
      expect(screen.getByTestId("studio-backup-file-error")).toBeTruthy();
    });

    const escapeManifest = makeValidManifest();
    escapeManifest.files[0] = {
      relativePath: "../escape.json",
      sizeBytes: 2,
      sha256: "a".repeat(64),
      contentBase64: "e30=",
    };
    fireEvent.change(input, {
      target: { files: [makeJsonFile("escape.json", JSON.stringify(escapeManifest))] },
    });
    await waitFor(() => {
      expect(screen.getByTestId("studio-backup-file-error")).toBeTruthy();
    });

    fireEvent.change(input, {
      target: { files: [makeJsonFile("tampered.json", JSON.stringify(makeValidManifest()))] },
    });
    await waitFor(() => {
      expect(
        (screen.getByTestId("studio-backup-verify-submit") as HTMLButtonElement).disabled,
      ).toBe(false);
    });

    fireEvent.click(screen.getByTestId("studio-backup-verify-submit"));
    await waitFor(() => {
      expect(screen.getByTestId("studio-backup-verify-invalid")).toBeTruthy();
    });
    expect(
      screen.getByTestId("studio-backup-verify-error-list").querySelectorAll("li"),
    ).toHaveLength(2);

    fireEvent.click(screen.getByTestId("studio-backup-verify-submit"));
    await waitFor(() => {
      expect(screen.getByTestId("studio-backup-verify-error")).toBeTruthy();
    });
  });

  it("hides verification controls fail-closed when capability is unavailable", async () => {
    const getStudioBackupManifest = vi.fn().mockResolvedValue({
      bundle: { studios: [], generatedAt: "2026-12-21T12:00:00.000Z" },
    });
    const verifyStudioBackup = vi.fn();

    renderWithQuery(
      <StudioBackupDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ getStudioBackupManifest, verifyStudioBackup }}
        canVerifyBackup={false}
      />,
    );

    expect(screen.getByTestId("studio-backup-verify-unavailable")).toBeTruthy();
    expect(screen.queryByTestId("studio-backup-file-input")).toBeNull();
    expect(verifyStudioBackup).not.toHaveBeenCalled();
  });

  it("ignores stale async file reads when a newer backup file is selected", async () => {
    const getStudioBackupManifest = vi.fn().mockResolvedValue({
      bundle: { studios: [], generatedAt: "2026-12-21T12:00:00.000Z" },
    });
    const verifyStudioBackup = vi.fn().mockResolvedValue({
      httpStatus: 200,
      verification: {
        valid: true,
        errors: [],
        verifiedFileCount: 1,
        totalBytes: 2,
        manifestSha256: "d".repeat(64),
      },
    });

    renderWithQuery(
      <StudioBackupDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ getStudioBackupManifest, verifyStudioBackup }}
        canVerifyBackup
      />,
    );

    let resolveSlowRead: ((text: string) => void) | undefined;
    const slowManifest = makeValidManifest();
    slowManifest.manifestSha256 = "c".repeat(64);
    const slowFile = new File(["{}"], "slow.json", { type: "application/json" });
    Object.defineProperty(slowFile, "text", {
      value: () =>
        new Promise<string>((resolve) => {
          resolveSlowRead = resolve;
        }),
    });

    const fastManifest = makeValidManifest();
    fastManifest.manifestSha256 = "d".repeat(64);
    const fastFile = makeJsonFile("fast.json", JSON.stringify(fastManifest));

    const input = screen.getByTestId("studio-backup-file-input");
    fireEvent.change(input, { target: { files: [slowFile] } });
    fireEvent.change(input, { target: { files: [fastFile] } });

    await waitFor(() => {
      expect(
        (screen.getByTestId("studio-backup-verify-submit") as HTMLButtonElement).disabled,
      ).toBe(false);
    });

    resolveSlowRead?.(JSON.stringify(slowManifest));
    await Promise.resolve();

    fireEvent.click(screen.getByTestId("studio-backup-verify-submit"));
    await waitFor(() => {
      expect(verifyStudioBackup).toHaveBeenCalledWith(
        expect.objectContaining({ manifestSha256: "d".repeat(64) }),
      );
    });
  });
});

import type { PutVisionResponse, VisionResponse } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { factoryKeys } from "@/lib/factory";
import { VisionPage } from "@/routes/vision";
import { renderWithClient } from "./utils";

vi.mock("@/components/on-demand", () => ({
  CodeEditor: ({ value, onChange }: { value: string; onChange: (value: string) => void }) => (
    <textarea
      aria-label="Vision markdown"
      data-testid="mock-vision-textarea"
      value={value}
      onChange={(e) => onChange(e.target.value)}
    />
  ),
  MultiFileDiff: ({
    oldFile,
    newFile,
  }: {
    oldFile: { contents: string };
    newFile: { contents: string };
  }) => (
    <div data-testid="mock-vision-diff">
      <pre data-testid="diff-before">{oldFile.contents}</pre>
      <pre data-testid="diff-after">{newFile.contents}</pre>
    </div>
  ),
}));

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function SwitchHarness() {
  const [pid, setPid] = useState("p-alpha");
  return (
    <>
      <button type="button" onClick={() => setPid("p-beta")}>
        Switch project
      </button>
      <VisionPage projectId={pid} />
    </>
  );
}

function doc(vision: string, seq: number): VisionResponse {
  return {
    projectId: "p-storefront",
    path: ".agent-flow/VISION.md",
    exists: true,
    vision,
    rev: `v1:testboot:${seq}:1:${"a".repeat(60)}${String(seq).padStart(4, "0")}`,
  };
}

describe("VisionPage conditional save and request generation separation", () => {
  it("keeps saved B when a delayed reconnect GET(A) arrives after PUT(B) succeeds", async () => {
    const client = createMockClient();
    const docA = doc("# Vision A", 1);
    const docB: PutVisionResponse = { ...doc("# Vision B", 2), ok: true, exists: true };

    const delayedReconnectGet = deferred<VisionResponse>();
    const pendingPut = deferred<PutVisionResponse>();
    let getCalls = 0;

    vi.spyOn(client.factory, "vision").mockImplementation(() => {
      getCalls += 1;
      if (getCalls === 1) return Promise.resolve(docA);
      return delayedReconnectGet.promise;
    });
    const saveSpy = vi
      .spyOn(client.factory, "saveVision")
      .mockImplementation(() => pendingPut.promise);

    renderWithClient(<VisionPage projectId="p-storefront" />, client, { withRouter: true });

    const textarea = (await screen.findByTestId("mock-vision-textarea")) as HTMLTextAreaElement;
    expect(textarea.value).toBe("# Vision A");

    fireEvent.change(textarea, { target: { value: "# Vision B" } });
    fireEvent.click(screen.getByRole("button", { name: /Review & save/i }));
    fireEvent.click(await screen.findByRole("button", { name: /Save to file/i }));

    expect(saveSpy).toHaveBeenCalledWith("p-storefront", "# Vision B", {
      expectedRev: docA.rev,
    });

    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    expect(getCalls).toBe(2);

    await act(async () => {
      pendingPut.resolve(docB);
      await pendingPut.promise;
    });

    await waitFor(() => {
      expect(screen.getByText("Saved")).toBeTruthy();
    });
    expect(textarea.value).toBe("# Vision B");

    await act(async () => {
      delayedReconnectGet.resolve(docA);
      await delayedReconnectGet.promise;
    });

    expect(textarea.value).toBe("# Vision B");
    expect(screen.getByText("Saved")).toBeTruthy();
    expect(screen.queryByTestId("vision-conflict-banner")).toBeNull();
  });

  it("refreshes the editor on socket invalidation without discarding edits", async () => {
    const client = createMockClient();
    const get = vi
      .spyOn(client.factory, "vision")
      .mockResolvedValueOnce(doc("A", 1))
      .mockResolvedValueOnce(doc("B", 2))
      .mockResolvedValue(doc("C", 3));
    const { queryClient } = renderWithClient(<VisionPage projectId="p-storefront" />, client, {
      withRouter: true,
    });
    const editor = (await screen.findByTestId("mock-vision-textarea")) as HTMLTextAreaElement;
    expect(editor.value).toBe("A");
    await act(async () => {
      await queryClient.invalidateQueries({ predicate: (q) => q.queryKey[0] !== "snapshot" });
    });
    await waitFor(() => expect(editor.value).toBe("B"));
    fireEvent.change(editor, { target: { value: "my draft" } });
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: ["factory", "vision", "p-storefront"] });
    });
    expect(await screen.findByTestId("vision-conflict-banner")).toBeTruthy();
    expect(editor.value).toBe("my draft");
    expect(get).toHaveBeenCalledTimes(3);
  });

  it("preserves loser draft on 409 vision_conflict and lets the user re-save against the winner rev", async () => {
    const client = createMockClient();
    const docA = doc("# Vision A", 1);
    const docWinnerB = doc("# Vision B (winner)", 2);
    const docResavedC: PutVisionResponse = {
      ...doc("# Vision C (loser)", 3),
      ok: true,
      exists: true,
    };

    vi.spyOn(client.factory, "vision").mockResolvedValue(docA);
    const saveSpy = vi
      .spyOn(client.factory, "saveVision")
      .mockRejectedValueOnce(
        new ApiRequestError(
          409,
          "vision_conflict",
          "Vision changed since it was loaded; review the latest version before saving.",
          { conflictBody: docWinnerB },
        ),
      )
      .mockResolvedValueOnce(docResavedC);

    renderWithClient(<VisionPage projectId="p-storefront" />, client, { withRouter: true });

    const textarea = (await screen.findByTestId("mock-vision-textarea")) as HTMLTextAreaElement;
    expect(textarea.value).toBe("# Vision A");

    fireEvent.change(textarea, { target: { value: "# Vision C (loser)" } });
    fireEvent.click(screen.getByRole("button", { name: /Review & save/i }));
    fireEvent.click(await screen.findByRole("button", { name: /Save to file/i }));

    const banner = await screen.findByTestId("vision-conflict-banner");
    expect(banner.textContent).toContain("Save conflict");
    expect(textarea.value).toBe("# Vision C (loser)");

    fireEvent.click(screen.getByRole("button", { name: /Review & save/i }));
    expect((await screen.findByTestId("diff-before")).textContent).toBe("# Vision B (winner)");
    expect(screen.getByTestId("diff-after").textContent).toBe("# Vision C (loser)");

    fireEvent.click(screen.getByRole("button", { name: /Save to file/i }));
    await waitFor(() => {
      expect(screen.getByText("Saved")).toBeTruthy();
    });
    expect(saveSpy).toHaveBeenNthCalledWith(1, "p-storefront", "# Vision C (loser)", {
      expectedRev: docA.rev,
    });
    expect(saveSpy).toHaveBeenNthCalledWith(2, "p-storefront", "# Vision C (loser)", {
      expectedRev: docWinnerB.rev,
    });
    expect(textarea.value).toBe("# Vision C (loser)");
    expect(screen.queryByTestId("vision-conflict-banner")).toBeNull();
  });

  it("blocks delayed Project A GET response after switching to Project B without remount", async () => {
    const client = createMockClient();
    const docA: VisionResponse = {
      ...doc("# Vision From Project A", 1),
      projectId: "p-alpha",
    };
    const docB: VisionResponse = {
      ...doc("# Vision From Project B", 1),
      projectId: "p-beta",
    };

    const delayedGetA = deferred<VisionResponse>();
    vi.spyOn(client.factory, "vision").mockImplementation((pid) => {
      if (pid === "p-alpha") return delayedGetA.promise;
      return Promise.resolve(docB);
    });

    renderWithClient(<SwitchHarness />, client, {
      withRouter: true,
    });

    fireEvent.click(await screen.findByRole("button", { name: "Switch project" }));

    const textarea = (await screen.findByTestId("mock-vision-textarea")) as HTMLTextAreaElement;
    await waitFor(() => {
      expect(textarea.value).toBe("# Vision From Project B");
    });

    await act(async () => {
      delayedGetA.resolve(docA);
      await delayedGetA.promise;
    });

    expect(textarea.value).toBe("# Vision From Project B");
    expect(screen.getByText("Saved")).toBeTruthy();
    expect(screen.queryByTestId("vision-conflict-banner")).toBeNull();
  });

  it("keeps 409 exists:false conflict snapshot in shared vision cache when delayed equal-seq or rotated-boot GET arrives", async () => {
    const client = createMockClient();
    const initialDoc = doc("# Vision A", 1);
    const staleEqualSeqGet: VisionResponse = {
      ...initialDoc,
      rev: `v1:testboot:1:1:${"b".repeat(64)}`,
    };
    const deletedOnDiskConflict: VisionResponse = {
      projectId: "p-storefront",
      path: ".agent-flow/VISION.md",
      exists: false,
      vision: "",
      rev: `v1:testboot:1:0:${"0".repeat(64)}`,
    };
    const staleRotatedBootGet: VisionResponse = {
      ...initialDoc,
      rev: `v1:rotatedboot:1:1:${"c".repeat(64)}`,
    };

    const delayedEqualSeq = deferred<VisionResponse>();
    const delayedRotatedBoot = deferred<VisionResponse>();
    const freshAfterConflict = doc("# Vision Fresh", 2);
    const pendingPut = deferred<PutVisionResponse>();
    let getCalls = 0;

    vi.spyOn(client.factory, "vision").mockImplementation(() => {
      getCalls += 1;
      if (getCalls === 1) return Promise.resolve(initialDoc);
      if (getCalls === 2) return delayedEqualSeq.promise;
      if (getCalls === 3) return delayedRotatedBoot.promise;
      return Promise.resolve(freshAfterConflict);
    });
    vi.spyOn(client.factory, "saveVision").mockImplementation(() => pendingPut.promise);

    const { queryClient } = renderWithClient(<VisionPage projectId="p-storefront" />, client, {
      withRouter: true,
    });

    const textarea = (await screen.findByTestId("mock-vision-textarea")) as HTMLTextAreaElement;
    expect(textarea.value).toBe("# Vision A");

    fireEvent.change(textarea, { target: { value: "# My Local Draft" } });
    fireEvent.click(screen.getByRole("button", { name: /Review & save/i }));
    fireEvent.click(await screen.findByRole("button", { name: /Save to file/i }));

    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    expect(getCalls).toBe(2);

    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    expect(getCalls).toBe(3);

    await act(async () => {
      pendingPut.reject(
        new ApiRequestError(
          409,
          "vision_conflict",
          "Vision changed since it was loaded; review the latest version before saving.",
          { conflictBody: deletedOnDiskConflict },
        ),
      );
      await pendingPut.promise.catch(() => {});
    });

    expect(await screen.findByTestId("vision-conflict-banner")).toBeTruthy();
    await waitFor(() => {
      expect(queryClient.getQueryData<VisionResponse>(factoryKeys.vision("p-storefront"))).toEqual(
        deletedOnDiskConflict,
      );
    });

    await act(async () => {
      delayedEqualSeq.resolve(staleEqualSeqGet);
      await delayedEqualSeq.promise;
    });

    expect(queryClient.getQueryData<VisionResponse>(factoryKeys.vision("p-storefront"))).toEqual(
      deletedOnDiskConflict,
    );
    expect(textarea.value).toBe("# My Local Draft");

    await act(async () => {
      delayedRotatedBoot.resolve(staleRotatedBootGet);
      await delayedRotatedBoot.promise;
    });

    expect(queryClient.getQueryData<VisionResponse>(factoryKeys.vision("p-storefront"))).toEqual(
      deletedOnDiskConflict,
    );
    expect(textarea.value).toBe("# My Local Draft");

    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    expect(getCalls).toBe(4);
    await waitFor(() => {
      expect(queryClient.getQueryData<VisionResponse>(factoryKeys.vision("p-storefront"))).toEqual(
        freshAfterConflict,
      );
    });
  });
});

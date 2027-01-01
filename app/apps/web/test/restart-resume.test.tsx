import type { Session } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { RestartResume } from "@/components/thread/restart-resume";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

it("continues a chat cut by a restart once and then hides the button", async () => {
  const resume = vi.fn(async () => {});
  const isResumable = vi.fn(async (id: string) => id === "s-cut");
  renderWithClient(
    <RestartResume session={{ id: "s-cut", status: "idle" } as Session} running={false} />,
    { ...createMockClient(), restartResume: { isResumable, resume } },
  );
  fireEvent.click(await screen.findByTestId("restart-resume-btn"));
  await waitFor(() => expect(screen.queryByTestId("restart-resume")).toBeNull());
  expect(resume).toHaveBeenCalledExactlyOnceWith("s-cut");
});

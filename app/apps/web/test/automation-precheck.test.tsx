import type { AutomationListItem, AutomationTemplate } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RunConflictCard } from "@/components/automations/run-conflict";
import { TemplatesGallery } from "@/components/automations/templates-gallery";
import { useAutomationActions } from "@/components/automations/use-automation-actions";
import { ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { useLocaleStore } from "@/stores/locale";

vi.mock("@tanstack/react-router", () => ({
  useNavigate: () => vi.fn(),
  Link: ({ children }: { children: ReactNode }) => <span>{children}</span>,
}));

vi.mock("@/lib/queries", () => ({
  useProject: () => ({ id: "p-1", name: "Demo", kind: "local", timezone: "UTC" }),
}));

const ITEM: AutomationListItem = {
  automation: {
    id: "auto-1",
    name: "Nightly sweep",
    description: null,
    enabled: true,
    source: "database",
    templateId: null,
    trigger: { type: "cron", expression: "0 9 * * 1-5" },
    action: { type: "start_session", prompt: "Run sweep." },
    target: { type: "project", projectId: "p-1" },
    guards: {
      overlapPolicy: "skip-if-running",
      maxConcurrent: 1,
      maxPerDay: null,
      quietHours: null,
      catchUpMissed: false,
    },
    workKey: "automation:nightly-sweep",
    createdBy: "user",
    createdAt: "2026-12-13T00:00:00.000Z",
    updatedAt: "2026-12-13T00:00:00.000Z",
  },
  states: [
    {
      projectId: "p-1",
      enabled: true,
      enabledOverride: null,
      paused: false,
      nextRunAt: null,
      skipNextAt: null,
    },
  ],
  lastRun: null,
  path: null,
  readOnly: false,
};

beforeEach(() => {
  useLocaleStore.setState({ language: "en" });
});

afterEach(() => {
  cleanup();
});

describe("automation precheck before run and conflict retry", () => {
  it("runs validateArgs before manual run and blocks mutating run on precheck failure", async () => {
    const get = vi.fn().mockResolvedValue(ITEM);
    const validateArgs = vi
      .fn()
      .mockRejectedValueOnce(new ApiRequestError(400, "invalid_datetime", "Invalid date"))
      .mockResolvedValueOnce({ ok: true as const });
    const run = vi.fn().mockResolvedValue({
      status: "started",
      sessionId: "sess-1",
      runId: "run-1",
    });

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = {
      automations: { get, validateArgs, run },
    } as unknown as CodeDenClient;
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>{children}</ClientProvider>
      </QueryClientProvider>
    );

    const { result } = renderHook(() => useAutomationActions("p-1"), { wrapper });

    result.current.run.mutate({ id: "auto-1", name: "Nightly sweep" });
    await waitFor(() => {
      expect(validateArgs).toHaveBeenCalledTimes(1);
    });
    expect(run).not.toHaveBeenCalled();

    result.current.run.mutate({ id: "auto-1", name: "Nightly sweep" });
    await waitFor(() => {
      expect(run).toHaveBeenCalledTimes(1);
    });
    expect(validateArgs).toHaveBeenCalledTimes(2);
    expect(validateArgs).toHaveBeenLastCalledWith({
      projectId: "p-1",
      trigger: ITEM.automation.trigger,
    });
  });

  it("validates args before conflict retry and never calls run when precheck fails", async () => {
    const get = vi.fn().mockResolvedValue(ITEM);
    const validateArgs = vi
      .fn()
      .mockRejectedValue(new ApiRequestError(400, "invalid_datetime", "Invalid quiet hours"));
    const run = vi.fn();

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = {
      automations: { get, validateArgs, run },
    } as unknown as CodeDenClient;

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <RunConflictCard
            projectId="p-1"
            onClose={() => {}}
            conflict={{
              automationId: "auto-1",
              name: "Nightly sweep",
              workKey: "automation:nightly-sweep",
              existing: [],
            }}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const waitButton = screen.getByRole("button", { name: /wait/i });
    fireEvent.click(waitButton);

    await waitFor(() => {
      expect(validateArgs).toHaveBeenCalledTimes(1);
    });
    expect(run).not.toHaveBeenCalled();
  });

  it("blocks TemplatesGallery create with 0 mutating calls when validateArgs fails", async () => {
    const template: AutomationTemplate = {
      id: "tpl-1",
      name: "Weekly Check",
      description: "Checks deps.",
      source: "builtin",
      path: null,
      starter: false,
      requiresGithub: false,
      trigger: { type: "cron", expression: "0 9 * * 1" },
      action: { type: "start_session", prompt: "Check deps." },
      guards: ITEM.automation.guards,
      workKey: "automation:weekly-check",
    };
    const templates = vi.fn().mockResolvedValue([template]);
    const list = vi.fn().mockResolvedValue({ automations: [], errors: [] });
    const validateArgs = vi
      .fn()
      .mockRejectedValue(new ApiRequestError(400, "invalid_datetime", "Bad schedule"));
    const create = vi.fn();

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = {
      automations: { templates, list, validateArgs, create },
    } as unknown as CodeDenClient;

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <TemplatesGallery projectId="p-1" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const addButton = await screen.findByRole("button", { name: /add and enable/i });
    fireEvent.click(addButton);

    await waitFor(() => {
      expect(validateArgs).toHaveBeenCalledTimes(1);
    });
    expect(create).not.toHaveBeenCalled();
  });
});

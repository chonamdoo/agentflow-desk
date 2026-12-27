import type {
  AgentConfigFile,
  AgentSkill,
  ProviderInfo,
  SnapshotProviderDescriptor,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, renderHook, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { useSkillSwitches } from "@/components/agents/skill-switches";
import { AddAccountDialog } from "@/components/settings/add-account-dialog";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { renderWithClient } from "./utils";

function makeProviderInfo(id: string, displayName: string): ProviderInfo {
  return {
    id,
    displayName,
    models: [],
    capabilities: {
      resume: true,
      steer: true,
      interrupt: true,
      approvals: true,
      userQuestions: false,
      subagents: false,
      rollback: false,
      fork: false,
      images: false,
      planMode: false,
      reasoningEffort: true,
      mcp: true,
      skills: true,
      officialLogin: false,
      isolatedMultiProfile: true,
    },
  };
}

describe("fourth-provider UI parity", () => {
  it("defaults AddAccountDialog to the first server-provided provider including kimi and custom-cli", async () => {
    const client = createMockClient();
    const createSpy = vi.fn(client.providerAccounts.create);
    client.providerAccounts.create = createSpy;

    renderWithClient(
      <AddAccountDialog
        open
        onOpenChange={vi.fn()}
        providers={[
          makeProviderInfo("kimi", "Kimi CLI"),
          makeProviderInfo("custom-cli", "Custom CLI"),
        ]}
        onCreated={vi.fn()}
      />,
      client,
    );

    const select = (await screen.findByLabelText("서비스")) as HTMLSelectElement;
    expect(select.value).toBe("kimi");
    expect([...select.options].map((opt) => opt.value)).toEqual(["kimi", "custom-cli"]);

    fireEvent.change(select, { target: { value: "custom-cli" } });
    fireEvent.change(screen.getByLabelText("인증 방식"), { target: { value: "api_key" } });
    fireEvent.change(screen.getByLabelText("API 키"), { target: { value: "secret-key" } });
    fireEvent.click(screen.getByRole("button", { name: "추가" }));

    await waitFor(() =>
      expect(createSpy).toHaveBeenCalledWith(
        expect.objectContaining({ providerKind: "custom-cli", authMode: "api_key" }),
      ),
    );
  });

  it("reads skillSwitches capability from server descriptors for unseen providers", async () => {
    const makeFile = (provider: string, name: string): AgentConfigFile => ({
      root: "home",
      provider,
      kind: "skill",
      scope: "user",
      name,
      path: `.${provider}/skills/${name}/SKILL.md`,
      absolutePath: `/home/user/.${provider}/skills/${name}/SKILL.md`,
      exists: true,
      sizeBytes: 10,
      modifiedAt: null,
    });
    const skills: AgentSkill[] = [
      {
        provider: "kimi",
        scope: "user",
        name: "kimi-skill",
        file: makeFile("kimi", "kimi-skill"),
        enabled: false,
        setIn: "/home/user/.kimi/config.toml",
      },
      {
        provider: "custom-cli",
        scope: "user",
        name: "custom-skill",
        file: makeFile("custom-cli", "custom-skill"),
        enabled: false,
        setIn: "/home/user/.custom-cli/config.toml",
      },
    ];
    const base = createMockClient();
    const client = {
      ...base,
      agentConfig: {
        ...base.agentConfig,
        listSkills: vi.fn(async () => ({ skills })),
      },
    };
    const descriptors: SnapshotProviderDescriptor[] = [
      { id: "kimi", displayName: "Kimi CLI", capabilities: { skillSwitches: true } },
      { id: "custom-cli", displayName: "Custom CLI", capabilities: { skillSwitches: false } },
    ];
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(snapshotKey, { providers: descriptors });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>{children}</ClientProvider>
      </QueryClientProvider>
    );

    const { result } = renderHook(() => useSkillSwitches(null), { wrapper });
    await waitFor(() => expect(result.current.isPending).toBe(false));

    const [firstSkill, secondSkill] = skills;
    if (!firstSkill || !secondSkill) throw new Error("expected two skills");
    expect(result.current.addon(firstSkill.file)?.muted).toBe(true);
    expect(result.current.addon(secondSkill.file)).toBeUndefined();
  });
});

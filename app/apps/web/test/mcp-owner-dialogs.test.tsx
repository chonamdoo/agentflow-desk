import type { McpMarketplaceInstallView } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { McpMarketplaceView } from "@/components/mcp-marketplace/McpMarketplaceView";
import {
  evaluateMcpInstallState,
  searchUsableMcpTools,
} from "@/components/mcp-marketplace/mcp-install-state";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const REMOTE: McpMarketplaceInstallView = {
  installId: "remote-notes",
  catalogId: "custom",
  name: "Remote notes",
  titleKo: "Remote notes",
  publisher: "owner",
  trustTier: "community_pinned",
  category: "dev_code",
  transport: "streamable-http",
  riskTier: "read_only",
  pinnedVersion: "custom",
  enabled: true,
  specWithoutSecrets: { type: "http", url: "https://notes.example.com/mcp" },
  vaultRefs: {},
  targetProviders: ["claude"],
  targetBotIds: [],
  toolManifestSha256: null,
  lastTestOk: true,
  lastTestError: null,
  lastToolCount: 1,
  discoveredTools: [{ name: "search_notes" }],
  installedAt: 1,
  updatedAt: 1,
};

function setup() {
  const client = createMockClient();
  vi.spyOn(client.mcpMarketplace, "installs").mockResolvedValue({ installs: [REMOTE] });
  const install = vi.spyOn(client.mcpMarketplace, "installCustom").mockResolvedValue({
    install: REMOTE,
    vaultWarnings: [{ code: "remember_unavailable", message: "kept in memory only" }],
  });
  const saveToken = vi.spyOn(client.mcpMarketplace, "saveOAuthToken").mockResolvedValue({});
  renderWithClient(<McpMarketplaceView />, client);
  return { client, install, saveToken };
}

const button = (name: RegExp) => screen.getByRole("button", { name });
const field = (name: RegExp) => screen.getByLabelText(name);
const fill = (name: RegExp, value: string) => fireEvent.change(field(name), { target: { value } });

async function openCustom(installId: string) {
  await screen.findByTestId("mcp-installed-row-remote-notes");
  await waitFor(() =>
    expect(button(/^(Add your own|직접 추가)$/).hasAttribute("disabled")).toBe(false),
  );
  fireEvent.click(button(/^(Add your own|직접 추가)$/));
  fill(/^(Name|이름)$/, "Files");
  fill(/^(Install ID|설치 ID)$/, installId);
}

describe("custom MCP server and OAuth token dialogs", () => {
  it("never carries a local secret over to a remote server and reports storage warnings", async () => {
    const { install } = setup();
    await openCustom("files");
    fill(/^(Command|실행 명령)$/, "node");
    fireEvent.click(button(/^(Add secret|비밀 값 추가)$/));
    fill(/^(Secret name|비밀 이름) 1$/, "LOCAL_KEY");
    fill(/^(Secret value|비밀 값) 1$/, "local-secret");
    fireEvent.click(screen.getByRole("checkbox", { name: /encrypted|암호화/ }));
    fireEvent.click(button(/^(Remote URL \(HTTP\)|원격 주소\(HTTP\))$/));
    expect(screen.queryByLabelText(/^(Secret value|비밀 값) 1$/)).toBeNull();
    fill(/^(Server URL|서버 URL)$/, "https://remote.example.com/mcp");
    fireEvent.click(screen.getByRole("checkbox", { name: /approve|승인/ }));
    fireEvent.click(button(/^(Add|추가)$/));
    await waitFor(() => expect(install).toHaveBeenCalled());
    expect(install.mock.calls[0]?.[0]).toMatchObject({ secrets: {} });
    expect(install.mock.calls[0]?.[0].rememberSecrets).toBeUndefined();
    expect((await screen.findByTestId("mcp-vault-warnings")).textContent).toContain(
      "kept in memory only",
    );
  });

  it("says which coding agents an SSE server will not reach", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...snapshot,
      providers: [
        { id: "claude", displayName: "Claude", capabilities: { mcpSseInstalls: true } },
        { id: "grok", displayName: "Grok Build", capabilities: { mcpSseInstalls: false } },
      ],
    });
    const blockedProviders = [{ provider: "grok", code: "sse_unsupported", reason: "not yet" }];
    vi.spyOn(client.mcpMarketplace, "installs").mockResolvedValue({
      installs: [{ ...REMOTE, transport: "sse", blockedProviders }],
    });
    renderWithClient(<McpMarketplaceView />, client);
    const notice = /SSE.*Grok Build|Grok Build.*SSE/;
    const row = await screen.findByTestId("mcp-installed-row-remote-notes");
    await waitFor(() => expect(within(row).getByRole("status").textContent).toMatch(notice));
    await openCustom("files");
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.click(dialog.getByRole("button", { name: "Grok Build" }));
    expect(dialog.queryByRole("status")).toBeNull();
    fireEvent.click(button(/^(Remote URL \(SSE\)|원격 주소\(SSE\))$/));
    expect(dialog.getByRole("status").textContent).toMatch(notice);
  });

  it("does not add over an install ID that already exists", async () => {
    const { install } = setup();
    await openCustom("remote-notes");
    fill(/^(Command|실행 명령)$/, "node");
    fireEvent.click(screen.getByRole("checkbox", { name: /approve|승인/ }));
    expect(button(/^(Add|추가)$/).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(install).not.toHaveBeenCalled();
  });

  it("keeps expiresIn 0, rejects other input and saves only to memory unless asked", async () => {
    const { saveToken } = setup();
    await screen.findByTestId("mcp-installed-row-remote-notes");
    const register = () => button(/^(Add OAuth token|OAuth 토큰 등록)$/);
    await waitFor(() => expect(register().hasAttribute("disabled")).toBe(false));
    fireEvent.click(register());
    fill(/^(Access token|액세스 토큰)$/, "token");
    fireEvent.click(screen.getByRole("checkbox", { name: /approve|승인/ }));
    const save = () => button(/^(Save|저장)$/);
    for (const bad of ["-1", "1.5", "soon"]) {
      fill(/Expires in|남은 시간/, bad);
      fireEvent.click(screen.getByRole("checkbox", { name: /approve|승인/ }));
      expect(save().hasAttribute("disabled")).toBe(true);
      expect(screen.getByRole("alert")).toBeTruthy();
      fireEvent.click(screen.getByRole("checkbox", { name: /approve|승인/ }));
    }
    fill(/Expires in|남은 시간/, "0");
    fireEvent.click(screen.getByRole("checkbox", { name: /approve|승인/ }));
    fireEvent.click(save());
    await waitFor(() => expect(saveToken).toHaveBeenCalled());
    expect(saveToken.mock.calls[0]?.[1].oauth.expiresIn).toBe(0);
    expect(saveToken.mock.calls[0]?.[1].rememberSecrets).toBeUndefined();
  });

  it("locks owner-only actions for a remote session", async () => {
    const client = createMockClient();
    vi.spyOn(client.mcpMarketplace, "installs").mockResolvedValue({ installs: [REMOTE] });
    vi.spyOn(client.diagnostics, "getRealtimeAuthContext").mockResolvedValue({
      mode: "ssh-attach",
    });
    renderWithClient(<McpMarketplaceView />, client);
    expect(await screen.findByTestId("mcp-owner-blocked")).toBeTruthy();
    await screen.findByTestId("mcp-installed-row-remote-notes");
    expect(button(/^(Add your own|직접 추가)$/).hasAttribute("disabled")).toBe(true);
    expect(button(/^(Add OAuth token|OAuth 토큰 등록)$/).hasAttribute("disabled")).toBe(true);
  });

  it("does not offer a server that needs a new OAuth token as usable", () => {
    const oauth = { authStatus: "needs_reauth", hasRefreshToken: false } as const;
    expect(evaluateMcpInstallState({ ...REMOTE, oauth }).usability).toBe("unusable");
    expect(searchUsableMcpTools([{ ...REMOTE, oauth }], "")).toEqual([]);
    expect(searchUsableMcpTools([REMOTE], "")).toHaveLength(1);
  });
});

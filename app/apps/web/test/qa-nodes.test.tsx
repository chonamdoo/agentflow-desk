import type { QaNodeListResponse } from "@codeden/contracts";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { NetworkSettings } from "@/components/settings/sections-network";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

type Node = QaNodeListResponse["nodes"][number];

function node(patch: Partial<Node> = {}): Node {
  return {
    nodeId: "node-1",
    sessionId: "session-1",
    label: "Studio Mac",
    platforms: ["android", "ios"],
    projectIds: [],
    online: true,
    state: "active",
    lastSeenAt: new Date(Date.now() - 5 * 60_000).toISOString(),
    ...patch,
  };
}

async function clientWith(
  nodes: () => Node[],
  opts: {
    remote?: boolean;
    expired?: boolean;
    signOutDevice?: CodeDenClient["network"]["signOutDevice"];
  } = {},
) {
  const client = createMockClient();
  const base = await client.network.status();
  const device = (id: string, label: string, scope: string, days = 1) => ({
    id,
    label,
    address: null,
    scope,
    expiresAt: new Date(Date.now() + days * 86_400_000).toISOString(),
    current: false,
    createdAt: new Date().toISOString(),
    lastSeenAt: new Date().toISOString(),
  });
  const listNodes = vi.fn(async () => ({ nodes: nodes(), anyOnline: true }));
  const signOutDevice = vi.fn(
    opts.signOutDevice ?? (async (id: string) => ({ ok: true as const, revoked: true, id })),
  );
  const custom: CodeDenClient = {
    ...client,
    qa: { ...client.qa, listNodes },
    network: {
      ...client.network,
      status: async () => ({
        ...base,
        remote: opts.remote ?? false,
        devices: [
          device("session-1", "Studio Mac", "qa:node", opts.expired ? -1 : 1),
          device("phone-1", "My Phone", "mobile:standard"),
        ],
      }),
      signOutDevice,
    },
  };
  return { custom, listNodes, signOutDevice };
}

describe("Settings › device test computers", () => {
  it("lists a connected computer once, outside the phone and signed-in device lists", async () => {
    const { custom } = await clientWith(() => [node()]);
    renderWithClient(<NetworkSettings />, custom);
    const row = await screen.findByTestId("qa-node-row");
    expect(row.textContent).toContain("Studio Mac");
    expect(row.textContent).toContain("Android · iOS · last connected 5 min ago");
    const phones = screen.getAllByTestId("tailscale-mobile-device");
    expect(phones).toHaveLength(1);
    expect(phones[0]?.textContent).toContain("My Phone");
    expect(screen.queryByTestId("network-device")).toBeNull();
  });

  it("shows nothing for revoked computers or an older server without session ids", async () => {
    const { custom, listNodes } = await clientWith(() => [
      node({ state: "revoked" }),
      node({ nodeId: "node-2", sessionId: undefined, state: undefined }),
    ]);
    renderWithClient(<NetworkSettings />, custom);
    await waitFor(() => expect(listNodes).toHaveBeenCalled());
    expect(await screen.findAllByTestId("tailscale-mobile-device")).toHaveLength(1);
    expect(screen.getAllByTestId("network-device")).toHaveLength(1);
    expect(screen.queryByTestId("qa-node-row")).toBeNull();
    expect(screen.queryByText("Device test computers")).toBeNull();
  });

  it("does not call a computer connected once its sign-in has run out", async () => {
    const { custom, listNodes } = await clientWith(() => [node()], { expired: true });
    renderWithClient(<NetworkSettings />, custom);
    await waitFor(() => expect(listNodes).toHaveBeenCalled());
    expect(await screen.findByTestId("network-device")).toBeTruthy();
    expect(screen.queryByTestId("qa-node-row")).toBeNull();
  });

  it("reads the list again after every device is signed out", async () => {
    let state = "active";
    const { custom } = await clientWith(() => [node({ state })]);
    custom.network.signOutAll = async () => {
      state = "revoked";
      return { ok: true };
    };
    renderWithClient(<NetworkSettings />, custom);
    await screen.findByTestId("qa-node-row");
    expect(screen.queryByTestId("network-device")).toBeNull();
    expect(screen.queryByText("No devices signed in.")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Sign out all" }));
    await waitFor(() => expect(screen.queryByTestId("qa-node-row")).toBeNull());
  });

  it("makes a command to run on the test computer instead of a phone QR code", async () => {
    const client = createMockClient();
    await client.network.tailscale.enable();
    const pair = vi.spyOn(client.network.tailscale, "pair");
    const projects = (await client.getSnapshot()).projects.filter((p) => p.archivedAt === null);
    const [first, ...rest] = projects;
    if (!first || rest.length === 0) throw new Error("needs two projects");
    renderWithClient(<NetworkSettings />, client);
    await userEvent.selectOptions(await screen.findByTestId("tailscale-pair-scope"), "qa:node");
    const make = screen.getByRole("button", { name: "Make a connect command" });
    const boxes = await within(screen.getByTestId("qa-node-projects")).findAllByRole("checkbox");
    expect(boxes.map((box) => (box as HTMLInputElement).checked)).toEqual(projects.map(() => true));
    for (const box of boxes) await userEvent.click(box);
    expect((make as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText("Pick at least one project to make the command.")).toBeTruthy();
    for (const p of rest) await userEvent.click(screen.getByRole("checkbox", { name: p.name }));
    await userEvent.click(make);
    const card = await screen.findByTestId("tailscale-pairing-card");
    expect(pair).toHaveBeenCalledWith({ scope: "qa:node", projectIds: rest.map((p) => p.id) });
    expect(card.textContent).toContain(rest.map((p) => p.name).join(", "));
    expect(card.textContent).not.toContain(first.name);
    const made = await pair.mock.results[0]?.value;
    const { baseUrl } = await client.network.tailscale.status();
    expect(within(card).getByTestId("tailscale-pair-uri").textContent).toBe(
      `qa-node pair --url ${baseUrl} --code ${made.code} --node-id ${made.nodeId} --device-name "$(hostname -s)" && qa-node run`,
    );
    expect(within(card).queryByTestId("qr-code")).toBeNull();
    expect(within(card).queryByTestId("tailscale-mobile-deeplink")).toBeNull();

    await userEvent.selectOptions(screen.getByTestId("tailscale-pair-scope"), "mobile:standard");
    await userEvent.click(screen.getByTestId("tailscale-pair-button"));
    await waitFor(() =>
      expect(
        within(screen.getByTestId("tailscale-pairing-card")).getByTestId("qr-code"),
      ).toBeTruthy(),
    );
  });

  it("asks for a project first when there is none to test", async () => {
    const client = createMockClient();
    await client.network.tailscale.enable();
    const snapshot = await client.getSnapshot();
    client.getSnapshot = async () => ({ ...snapshot, projects: [] });
    renderWithClient(<NetworkSettings />, client);
    await userEvent.selectOptions(await screen.findByTestId("tailscale-pair-scope"), "qa:node");
    expect(await screen.findByText(/Add a project first/)).toBeTruthy();
    const make = screen.getByRole("button", { name: "Make a connect command" });
    expect((make as HTMLButtonElement).disabled).toBe(true);
  });

  it("makes a new command for the same projects after the first one runs out", async () => {
    const client = createMockClient();
    await client.network.tailscale.enable();
    const make = client.network.tailscale.pair;
    const pair = vi.fn(async (input?: Parameters<typeof make>[0]) => ({
      ...(await make(input)),
      expiresAt: new Date(Date.now() - 1000).toISOString(),
    }));
    client.network.tailscale.pair = pair;
    renderWithClient(<NetworkSettings />, client);
    await userEvent.selectOptions(await screen.findByTestId("tailscale-pair-scope"), "qa:node");
    await within(screen.getByTestId("qa-node-projects")).findAllByRole("checkbox");
    await userEvent.click(screen.getByRole("button", { name: "Make a connect command" }));
    const expired = await screen.findByTestId("tailscale-pairing-expired");
    await userEvent.selectOptions(screen.getByTestId("tailscale-pair-scope"), "mobile:standard");
    await userEvent.click(within(expired).getAllByRole("button")[0] as HTMLElement);
    await waitFor(() => expect(pair).toHaveBeenCalledTimes(2));
    expect(pair.mock.calls[1]).toEqual(pair.mock.calls[0]);
  });

  it("does not ask for the list from a remote screen", async () => {
    const { custom, listNodes } = await clientWith(() => [node()], { remote: true });
    renderWithClient(<NetworkSettings />, custom);
    await screen.findByTestId("network-settings");
    expect(listNodes).not.toHaveBeenCalled();
    expect(screen.queryByTestId("qa-node-row")).toBeNull();
  });

  it("disconnects even when the session was already gone", async () => {
    let state = "active";
    const { custom, signOutDevice } = await clientWith(() => [node({ state })], {
      signOutDevice: async (id) => {
        state = "revoked";
        return { ok: true, revoked: false, id };
      },
    });
    renderWithClient(<NetworkSettings />, custom);
    const row = await screen.findByTestId("qa-node-row");
    await userEvent.click(within(row).getByRole("button", { name: "Disconnect Studio Mac" }));
    await waitFor(() => expect(screen.queryByTestId("qa-node-row")).toBeNull());
    expect(signOutDevice).toHaveBeenCalledWith("session-1");
  });

  it("keeps the computer listed when the server still has it connected", async () => {
    const { custom, listNodes } = await clientWith(() => [node()]);
    renderWithClient(<NetworkSettings />, custom);
    const row = await screen.findByTestId("qa-node-row");
    const before = listNodes.mock.calls.length;
    await userEvent.click(within(row).getByTestId("qa-node-disconnect"));
    await waitFor(() => expect(listNodes.mock.calls.length).toBeGreaterThan(before));
    await waitFor(() =>
      expect((screen.getByTestId("qa-node-disconnect") as HTMLButtonElement).disabled).toBe(false),
    );
    expect(screen.getByTestId("qa-node-row")).toBeTruthy();
  });
});

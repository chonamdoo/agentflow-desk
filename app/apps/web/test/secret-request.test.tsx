import type { SecretRequestAnswer, SecretRequestRecord } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { NetworkSettings } from "@/components/settings/sections-network";
import { SessionSecretRequests } from "@/components/thread/session-secret-requests";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import type { SecretRequestsApi } from "@/lib/api/secret-requests-api";
import { startRealtime } from "@/lib/realtime";
import { secretRequestsKey } from "@/lib/secret-requests";
import { emptyTranscript, type TranscriptState } from "@/lib/transcript/reducer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { liveClient } from "./support/realtime";
import { renderWithClient } from "./utils";

const PLAINTEXT = "plain-secret-4417";
const at = "2026-12-28T00:00:00Z";
const request: SecretRequestRecord = {
  requestId: "sr-1",
  sessionId: "sess-1",
  projectId: null,
  turnId: "turn-1",
  clientRequestId: null,
  label: "스토어 배포 키를 넣어 주세요",
  reason: "배포에 필요해요.",
  url: "https://store.example.com/keys",
  placeholder: null,
  delivery: "secretRef",
  fields: [
    { name: "key", label: "API 키", secret: true, optional: false },
    { name: "mail", label: "이메일", secret: false, optional: true },
  ],
  status: "pending",
  surfaceId: "surface-1",
  templateId: "af.secret.request",
  closeReason: null,
  expiresAtMs: 1_800_000_000_000,
  createdAt: at,
  updatedAt: at,
  answeredAt: null,
};

beforeEach(() => {
  useLocaleStore.getState().setLanguage("ko");
});

afterEach(() => {
  useConnectionStore.setState({ disconnected: false, viewOnly: false, auth: "unknown" });
});

function clientWith(api: Partial<SecretRequestsApi>) {
  const base = createMockClient();
  return { ...base, secretRequests: { ...base.secretRequests, ...api } };
}

function show(api: Partial<SecretRequestsApi>, archived = false) {
  return renderWithClient(
    <SessionSecretRequests sessionId="sess-1" archived={archived} />,
    clientWith(api),
  );
}

let openSession: (id: string, archived?: boolean) => void = () => {};

function OpenSession() {
  const [target, setTarget] = useState({ id: "sess-1", archived: false });
  openSession = (id, archived = false) => setTarget({ id, archived });
  return <SessionSecretRequests key={target.id} sessionId={target.id} archived={target.archived} />;
}

const keyInput = () => screen.findByLabelText("API 키") as Promise<HTMLInputElement>;
const save = () => screen.getByRole("button", { name: "보안 저장" }) as HTMLButtonElement;
const cachesOf = ({ queryClient }: ReturnType<typeof show>) =>
  JSON.stringify([
    queryClient
      .getQueryCache()
      .getAll()
      .map((q) => [q.queryKey, q.state]),
    queryClient
      .getMutationCache()
      .getAll()
      .map((m) => m.state),
    { ...localStorage },
    { ...sessionStorage },
    window.location.href,
  ]);

it("masks the value, sends it once and erases it before the server answers", async () => {
  let finish: () => void = () => {};
  let status: SecretRequestRecord["status"] = "pending";
  const answer = vi.fn(
    (_session: string, _request: string, _answer: SecretRequestAnswer) =>
      new Promise<{ status: "saved"; answeredAt: string }>((resolve) => {
        finish = () => {
          status = "saved";
          resolve({ status: "saved", answeredAt: at });
        };
      }),
  );
  const view = show({ list: async () => [{ ...request, status }], answer });
  const input = await keyInput();
  expect(input.type).toBe("password");
  expect(input.getAttribute("autocomplete")).toBe("off");
  expect(input.getAttribute("spellcheck")).toBe("false");
  expect(input.getAttribute("data-1p-ignore")).toBe("true");
  expect((screen.getByLabelText("이메일 (선택)") as HTMLInputElement).type).toBe("text");
  expect(save().disabled).toBe(true);

  fireEvent.change(input, { target: { value: PLAINTEXT } });
  fireEvent.click(screen.getByRole("button", { name: "API 키 보기" }));
  expect(input.type).toBe("text");
  expect(cachesOf(view)).not.toContain(PLAINTEXT);
  fireEvent.click(save());
  fireEvent.keyDown(input, { key: "Enter" });
  expect(input.value).toBe("");
  expect(input.type).toBe("password");
  expect(answer.mock.calls).toEqual([
    ["sess-1", "sr-1", { type: "save", values: { key: PLAINTEXT } }],
  ]);

  await act(async () => finish());
  expect(await screen.findByText("보안 저장됨 · 원문 비공개")).toBeTruthy();
  expect(cachesOf(view)).not.toContain(PLAINTEXT);
});

it("erases a typed value on decline, session change, archive and unmount", async () => {
  const answer = vi.fn(async () => {
    throw new ApiRequestError(500, "store_failed", "disk");
  });
  const client = clientWith({
    list: async (sessionId) => [{ ...request, sessionId }],
    answer,
  });
  const type = async () => fireEvent.change(await keyInput(), { target: { value: PLAINTEXT } });
  const erased = async () => expect((await keyInput()).value).toBe("");

  const first = renderWithClient(<OpenSession />, client);
  await type();
  fireEvent.click(screen.getByRole("button", { name: "거절" }));
  await erased();
  expect(answer).toHaveBeenCalledWith("sess-1", "sr-1", { type: "decline" });
  first.unmount();

  const second = renderWithClient(<OpenSession />, client);
  await type();
  act(() => openSession("sess-2"));
  await erased();
  act(() => openSession("sess-1"));
  await erased();
  await type();
  act(() => openSession("sess-1", true));
  expect(screen.getByTestId("secret-request-locked").dataset.lock).toBe("replayed");
  act(() => openSession("sess-1"));
  await erased();
  await type();
  second.unmount();
  renderWithClient(<OpenSession />, client);
  await erased();
});

it("takes field names that every object already has", async () => {
  const names = ["constructor", "toString", "__proto__"];
  const answer = vi.fn(async (..._args: Parameters<SecretRequestsApi["answer"]>) => {
    throw new ApiRequestError(500, "store_failed", "disk");
  });
  const fields = names.map((name) => ({ name, label: name, secret: true, optional: false }));
  show({ list: async () => [{ ...request, fields }], answer });
  const inputs = await Promise.all(
    names.map((name) => screen.findByLabelText(name) as Promise<HTMLInputElement>),
  );
  expect(inputs.map((input) => input.value)).toEqual(["", "", ""]);
  expect(save().disabled).toBe(true);
  for (const input of inputs) fireEvent.change(input, { target: { value: PLAINTEXT } });
  fireEvent.click(save());
  expect(inputs.map((input) => input.value)).toEqual(["", "", ""]);
  const sent = answer.mock.calls[0]?.[2];
  expect(sent?.type === "save" && "values" in sent && Object.entries(sent.values)).toEqual(
    names.map((name) => [name, PLAINTEXT]),
  );
  await screen.findByRole("alert");
});

it.each([
  ["saved", "보안 저장됨 · 원문 비공개"],
  ["declined", "거절됨"],
  ["cancelled", "요청 종료됨"],
  ["timed_out", "시간 초과"],
] as const)("keeps a %s request as one line after a newer turn", async (status, text) => {
  const root = { id: "root", turnIds: ["turn-1", "turn-2"] };
  useTranscriptsStore.setState({
    byId: {
      "sess-1": {
        ...emptyTranscript("sess-1"),
        rootThreadId: "root",
        threads: { root },
      } as unknown as TranscriptState,
    },
  });
  const turnIds = ["turn-1", "mcp-turn-1"];
  const list = async () =>
    turnIds.map((turnId) => ({ ...request, requestId: turnId, turnId, status }));
  const view = renderWithClient(<OpenSession />, clientWith({ list }));
  expect(await screen.findAllByText(text)).toHaveLength(2);
  expect(document.querySelector("input")).toBeNull();
  act(() => openSession("sess-1", true));
  expect(screen.queryByText(text)).toBeNull();
  view.unmount();
  useTranscriptsStore.setState({ byId: {} });
});

it.each([
  [403, "owner_required", "이 비밀 값은 소유자만 넣을 수 있어요."],
  [403, "forbidden", "이 기기는 보기만 할 수 있어요."],
  [409, "already_answered", "이미 답한 요청이에요."],
  [409, "agent_stopped", "AI가 멈춰서 요청이 끝났어요."],
  [409, "expired", "시간이 지나 요청이 끝났어요."],
  [500, "store_failed", "저장하지 못했어요."],
])("explains %s %s and keeps the raw server text out", async (status, code, text) => {
  show({
    list: async () => [request],
    answer: async () => {
      throw new ApiRequestError(status, code, "raw server text");
    },
  });
  fireEvent.change(await keyInput(), { target: { value: PLAINTEXT } });
  fireEvent.click(save());
  expect((await screen.findByRole("alert")).textContent).toContain(text);
  expect(document.body.textContent).not.toContain("raw server text");
});

it.each([
  ["owner_required", "owner"],
  ["forbidden", "readonly"],
])("locks a phone refused with %s only while a request waits", async (code, lock) => {
  const realtime = await liveClient();
  const client = {
    ...clientWith({
      list: async () => {
        throw new ApiRequestError(403, code, "refused");
      },
    }),
    ...realtime.client,
  };
  const view = renderWithClient(
    <SessionSecretRequests sessionId="sess-1" archived={false} />,
    client,
  );
  const stop = startRealtime(client, view.queryClient);
  await waitFor(() => expect(view.queryClient.getQueryData(["snapshot"])).toBeDefined());
  expect(screen.queryByTestId("secret-request-locked")).toBeNull();
  const push = (status: SecretRequestRecord["status"], step: number) =>
    act(() =>
      realtime.push({
        type: "events",
        events: [
          {
            type: "session.secret_request.updated",
            seq: realtime.snapshot.seq + step,
            sessionId: "sess-1",
            ts: at,
            payload: { sessionId: "sess-1", requestId: "sr-1", status, updatedAt: at },
          },
        ],
      }),
    );
  push("pending", 1);
  expect((await screen.findByTestId("secret-request-locked")).dataset.lock).toBe(lock);
  expect(document.querySelector("input")).toBeNull();
  push("saved", 2);
  await waitFor(() => expect(screen.queryByTestId("secret-request-locked")).toBeNull());
  push("pending", 3);
  await screen.findByTestId("secret-request-locked");
  act(() => realtime.push({ type: "resync", reason: "gap", seq: realtime.snapshot.seq + 9 }));
  await waitFor(() => expect(screen.queryByTestId("secret-request-locked")).toBeNull());
  stop();
});

it("follows live updates and forgets the requests of a deleted session", async () => {
  const realtime = await liveClient();
  let records: SecretRequestRecord[] = [];
  const client = { ...clientWith({ list: async () => records }), ...realtime.client };
  const view = renderWithClient(
    <SessionSecretRequests sessionId="sess-1" archived={false} />,
    client,
  );
  const stop = startRealtime(client, view.queryClient);
  await waitFor(() => expect(view.queryClient.getQueryData(["snapshot"])).toBeDefined());
  const event = { seq: realtime.snapshot.seq + 1, sessionId: "sess-1", ts: at };
  records = [request];
  act(() =>
    realtime.push({
      type: "events",
      events: [
        {
          ...event,
          type: "session.secret_request.updated",
          payload: { sessionId: "sess-1", requestId: "sr-1", status: "pending", updatedAt: at },
        },
      ],
    }),
  );
  await keyInput();
  view.rerender(<div />);
  act(() =>
    realtime.push({
      type: "events",
      events: [
        {
          ...event,
          seq: event.seq + 1,
          type: "session.deleted",
          payload: { sessionId: "sess-1" },
        },
      ],
    }),
  );
  expect(view.queryClient.getQueryData(secretRequestsKey("sess-1"))).toBeUndefined();
  stop();
});

it("lets only the owner's computer turn on phone entry, off by default", async () => {
  const client = createMockClient();
  const toggle = () => screen.findByTestId("mobile-secret-requests-toggle");
  const local = renderWithClient(<NetworkSettings />, client);
  await waitFor(async () => expect((await toggle()).hasAttribute("disabled")).toBe(false));
  expect((await toggle()).getAttribute("aria-checked")).toBe("false");
  fireEvent.click(await toggle());
  await waitFor(async () => expect((await toggle()).getAttribute("aria-checked")).toBe("true"));
  expect(await client.mobileAccess.getSecretRequests()).toBe(true);
  expect(await client.mobileAccess.getAccountManagement()).toBe(false);
  act(() => useConnectionStore.setState({ viewOnly: true }));
  expect((await toggle()).hasAttribute("disabled")).toBe(true);
  local.unmount();
  act(() => useConnectionStore.setState({ viewOnly: false }));

  const status = await client.network.status();
  renderWithClient(<NetworkSettings />, {
    ...client,
    network: { ...client.network, status: async () => ({ ...status, remote: true }) },
  });
  expect((await toggle()).hasAttribute("disabled")).toBe(true);
  expect(await screen.findByText("이 컴퓨터의 소유자만 바꿀 수 있어요.")).toBeTruthy();
});

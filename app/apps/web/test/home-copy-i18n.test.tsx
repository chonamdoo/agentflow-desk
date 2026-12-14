import type { Capabilities, Session } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { Composer, SessionComposer } from "@/components/composer/composer";
import { ComposerBox } from "@/components/composer/composer-box";
import type { Dictation } from "@/components/composer/use-dictation";
import { VoiceButton } from "@/components/composer/voice-button";
import { createMockClient } from "@/lib/api/mock";
import { MESSAGES } from "@/lib/i18n";
import { HomePage } from "@/routes/home";
import { useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function makeCapabilities(githubState: "available" | "unavailable"): Capabilities {
  return {
    schema: 1,
    items: {
      "github.sync":
        githubState === "available"
          ? { state: "available" }
          : { state: "unavailable", reason: "not_built" },
    },
  };
}

function makeHomeClient({
  emptyProjects,
  capabilities,
}: {
  emptyProjects: boolean;
  capabilities?: Capabilities;
}) {
  const base = createMockClient();
  return {
    ...base,
    getSnapshot: async () => {
      const snap = await base.getSnapshot();
      return {
        ...snap,
        projects: emptyProjects ? [] : snap.projects,
        capabilities: capabilities ?? makeCapabilities("unavailable"),
        sessions: snap.sessions.filter((s) => s.role !== "orchestrator"),
        roleSessions: { orchestrator: null, pms: {} },
      };
    },
  };
}

function makeDictation(overrides: Partial<Dictation> = {}): Dictation {
  return {
    engine: {
      supported: true,
      live: "interim",
      finishesAfterStop: false,
      start: vi.fn(),
      stop: vi.fn(),
    },
    phase: "idle",
    draft: "",
    pending: 0,
    heard: false,
    level: { get: () => null, set: vi.fn(), subscribe: () => () => {} },
    combo: "mod+shift+m",
    pushToTalk: null,
    start: vi.fn(),
    stop: vi.fn(),
    toggle: vi.fn(),
    ...overrides,
  };
}

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  act(() => useLocaleStore.getState().setLanguage("en"));
});

describe("G-29: Home empty-state and D-option neutral starters", () => {
  it("shows neutral D-option Home copy and 3 starters without dev-only bias in English and Korean", async () => {
    const client = makeHomeClient({ emptyProjects: true });
    const enView = renderWithClient(<HomePage />, client, { withRouter: true });

    expect(await screen.findByTestId("home-starter-writing")).toBeTruthy();
    expect(screen.getByText(MESSAGES.en["home.heading"])).toBeTruthy();
    expect(screen.getByText(MESSAGES.en["home.subtitle"])).toBeTruthy();
    expect(screen.getByText(MESSAGES.en["home.hint"])).toBeTruthy();
    expect(screen.getByRole("button", { name: MESSAGES.en["home.starterWriting"] })).toBeTruthy();
    expect(screen.getByRole("button", { name: MESSAGES.en["home.starterTodo"] })).toBeTruthy();
    expect(
      screen.getByRole("button", { name: MESSAGES.en["home.starterResumeProject"] }),
    ).toBeTruthy();
    expect(screen.queryByText(/Run a security audit/i)).toBeNull();
    expect(screen.queryByText(/pull requests are waiting/i)).toBeNull();
    expect(screen.queryByText(/Triage the open issues/i)).toBeNull();

    const enBox = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    expect(enBox.placeholder).toBe(MESSAGES.en["composer.placeholder.orchestratorEmpty"]);

    fireEvent.click(screen.getByRole("button", { name: MESSAGES.en["home.starterWriting"] }));
    expect(enBox.value).toBe(MESSAGES.en["home.starterWritingDraft"]);
    enView.unmount();

    useComposerStore.setState({ drafts: {} });
    act(() => useLocaleStore.getState().setLanguage("ko"));
    renderWithClient(<HomePage />, client, { withRouter: true });

    expect(await screen.findByTestId("home-starter-writing")).toBeTruthy();
    expect(screen.getByText(MESSAGES.ko["home.heading"])).toBeTruthy();
    expect(screen.getByText(MESSAGES.ko["home.subtitle"])).toBeTruthy();
    expect(screen.getByText(MESSAGES.ko["home.hint"])).toBeTruthy();
    expect(screen.getByRole("button", { name: MESSAGES.ko["home.starterWriting"] })).toBeTruthy();
    expect(screen.getByRole("button", { name: MESSAGES.ko["home.starterTodo"] })).toBeTruthy();
    expect(
      screen.getByRole("button", { name: MESSAGES.ko["home.starterResumeProject"] }),
    ).toBeTruthy();
    expect(screen.queryByText(/보안 감사/)).toBeNull();
    expect(screen.queryByText(/풀 리퀘스트/)).toBeNull();

    const koBox = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    expect(koBox.placeholder).toBe(MESSAGES.ko["composer.placeholder.orchestratorEmpty"]);
  });

  it("keeps Home neutral regardless of github.sync capability and opens searchable project picker", async () => {
    const unavailableClient = makeHomeClient({
      emptyProjects: false,
      capabilities: makeCapabilities("unavailable"),
    });
    const first = renderWithClient(<HomePage />, unavailableClient, { withRouter: true });

    expect(await screen.findByTestId("home-starter-writing")).toBeTruthy();
    expect(screen.getByText(MESSAGES.en["home.subtitle"])).toBeTruthy();
    expect(screen.getByTestId("home-starter-todo")).toBeTruthy();
    expect(screen.getByTestId("home-starter-resume-project")).toBeTruthy();
    expect(screen.queryByText(MESSAGES.en["home.suggestion4Github"])).toBeNull();
    first.unmount();

    const availableClient = makeHomeClient({
      emptyProjects: false,
      capabilities: makeCapabilities("available"),
    });
    renderWithClient(<HomePage />, availableClient, { withRouter: true });
    expect(await screen.findByTestId("home-starter-resume-project")).toBeTruthy();
    expect(screen.queryByText(MESSAGES.en["home.suggestion4Github"])).toBeNull();
  });
});

describe("G-58: Composer and VoiceButton i18n in Korean and English", () => {
  it("localizes ComposerBox aria-labels and attachments button in Korean", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    renderWithClient(
      <ComposerBox
        draftKey="ko-box"
        placeholder={MESSAGES.ko["composer.placeholder.agent"]}
        onKeyDown={() => {}}
      >
        <span />
      </ComposerBox>,
      createMockClient(),
    );

    expect(screen.getByRole("group", { name: MESSAGES.ko["composer.boxAria"] })).toBeTruthy();
    expect(screen.getByRole("textbox", { name: MESSAGES.ko["composer.messageAria"] })).toBeTruthy();
    expect(screen.getByRole("button", { name: MESSAGES.ko["composer.attachAria"] })).toBeTruthy();
    expect(
      screen.getByRole("button", { name: /^(받아쓰기 ·|이 브라우저에서는 음성 받아쓰기)/ }),
    ).toBeTruthy();
  });

  it("localizes VoiceButton states in Korean", () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));

    const unsupported = renderWithClient(
      <VoiceButton
        dictation={makeDictation({
          engine: {
            supported: false,
            live: "interim",
            finishesAfterStop: false,
            start: vi.fn(),
            stop: vi.fn(),
          },
        })}
      />,
      createMockClient(),
    );
    expect(
      screen.getByRole("button", { name: MESSAGES.ko["composer.voice.unsupported"] }),
    ).toBeTruthy();
    unsupported.unmount();

    const finishing = renderWithClient(
      <VoiceButton dictation={makeDictation({ phase: "finishing" })} />,
      createMockClient(),
    );
    expect(
      screen.getByRole("button", { name: MESSAGES.ko["composer.voice.transcribing"] }),
    ).toBeTruthy();
    finishing.unmount();

    const listening = renderWithClient(
      <VoiceButton dictation={makeDictation({ phase: "listening" })} />,
      createMockClient(),
    );
    expect(screen.getByRole("button", { name: MESSAGES.ko["composer.voice.stop"] })).toBeTruthy();
    listening.unmount();

    renderWithClient(
      <VoiceButton dictation={makeDictation({ pushToTalk: "alt+space" })} />,
      createMockClient(),
    );
    expect(
      screen.getByRole("button", { name: /받아쓰기 · .* · 길게 누르기 Alt\+Space/ }),
    ).toBeTruthy();
  });

  it.each([
    ["supervised", "worker-repo"],
    ["read_only", MESSAGES.en["role.readonly"]],
  ] as const)("shows the worker execution location for %s autonomy", async (autonomy, label) => {
    const client = createMockClient();
    const base = (await client.getSnapshot()).sessions.find((s) => s.role === "agent");
    if (!base) throw new Error("expected mock agent session");
    const session: Session = {
      ...base,
      role: "worker",
      autonomy,
      worktreePath: "/tmp/worker-repo",
      branch: null,
      scope: { projectId: base.projectId },
    };
    renderWithClient(<SessionComposer session={session} running={false} />, client);
    expect((await screen.findByTestId("execution-location-bar")).textContent).toBe(label);
  });

  it("localizes SessionComposer placeholders, steer/queue controls, and ExecutionLocationBar in Korean", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const base = createMockClient();
    const snap0 = await base.getSnapshot();
    const orch = snap0.sessions.find((s) => s.role === "orchestrator");
    if (!orch) throw new Error("expected mock orchestrator session");
    const session: Session = {
      ...orch,
      id: "s-ko-running",
      worktreePath: null,
    };
    const steerProvider = snap0.runner.providers[0];
    if (!steerProvider) throw new Error("expected mock provider");
    const client = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          runner: {
            ...snap.runner,
            providers: [
              {
                ...steerProvider,
                id: session.provider,
                capabilities: { ...steerProvider.capabilities, steer: true },
              },
            ],
          },
        };
      },
    };

    const view = renderWithClient(<SessionComposer session={session} running />, client);

    const box = (await screen.findByRole("combobox", {
      name: MESSAGES.ko["composer.messageAria"],
    })) as HTMLTextAreaElement;
    await waitFor(() => {
      expect(box.placeholder).toBe(MESSAGES.ko["composer.placeholder.running"]);
    });
    expect(screen.getByText(MESSAGES.ko["role.readonlyNoWorktree"])).toBeTruthy();
    expect(
      await screen.findByRole("button", { name: MESSAGES.ko["composer.mode.queue"] }),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: MESSAGES.ko["composer.mode.steer"] })).toBeTruthy();

    fireEvent.change(box, { target: { value: "후속 지시" } });
    expect(screen.getByRole("button", { name: MESSAGES.ko["composer.queueMessage"] })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["composer.mode.steer"] }));
    expect(screen.getByRole("button", { name: MESSAGES.ko["composer.steerMessage"] })).toBeTruthy();
    view.unmount();

    const idleView = renderWithClient(
      <Composer
        draftKey="ko-idle"
        source={{ kind: "project", projectId: "p-storefront", provider: session.provider }}
        placeholder={MESSAGES.ko["composer.placeholder.pm"]}
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );
    const idleBox = screen.getByRole("combobox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    expect(idleBox.placeholder).toBe(MESSAGES.ko["composer.placeholder.pm"]);
    expect(screen.getByRole("button", { name: MESSAGES.ko["role.send"] })).toBeTruthy();
    idleView.unmount();
  });
});

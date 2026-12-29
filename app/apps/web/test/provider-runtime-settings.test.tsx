import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProviderRuntimeSettings } from "@/components/settings/provider-runtime-settings";
import { ClientProvider } from "@/lib/api";

const mockUpdateAccount = vi.fn();
let fetchHandler: (url: string, init?: RequestInit) => Response;

vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) =>
  Promise.resolve(fetchHandler(String(input), init)),
);

function makeResponse() {
  return {
    host: {
      hostKind: "local_mac",
      hostId: "mac-test-1",
      supportsLocalPaths: true,
    },
    project: null,
    reservedEnvPrefixes: ["AF_", "AFDESK_", "AGENT_FLOW_", "CODEDEN_", "LD_", "DYLD_"],
    providers: [
      {
        providerId: "codex",
        displayName: "Codex",
        defaultBinaryName: "codex",
        defaultConfigDir: "~/.codex",
        configDirNote: null,
        argsNote: null,
        capabilities: {
          commandSupported: true,
          configDirSupported: true,
          profileDirSupported: true,
          profileDirEnv: "CODEX_HOME",
          exactProfileDirRequired: false,
          argsSupported: true,
          envVarsSupported: true,
        },
        reservedEnvVars: ["CODEX_HOME", "HOME", "PATH"],
        global: {
          command: null,
          configDir: null,
          args: [],
          env: { GLOBAL_ONLY: "yes" },
          unsetEnv: [],
        },
        projectOverride: null,
        effective: {
          command: null,
          configDir: null,
          args: [],
          env: { GLOBAL_ONLY: "yes" },
          unsetEnv: [],
        },
        accounts: [
          {
            id: "acc-work",
            displayName: "업무",
            profileIsolation: "isolated_dir",
            profileDir: "profiles/acc-work",
            defaultProfileDir: "profiles/acc-work",
            effectiveProfileDir: "profiles/acc-work",
            exactProfileDirRequired: false,
          },
          {
            id: "acc-host",
            displayName: "기본",
            profileIsolation: "host_default",
            profileDir: null,
            defaultProfileDir: "profiles/acc-host",
            effectiveProfileDir: "profiles/acc-host",
            exactProfileDirRequired: false,
          },
        ],
      },
      {
        providerId: "agy",
        displayName: "Antigravity",
        defaultBinaryName: "agy",
        defaultConfigDir: null,
        configDirNote: "이 프로바이더는 별도 설정 폴더 지정을 지원하지 않습니다.",
        argsNote: "이 프로바이더는 추가 실행 인수를 지원하지 않습니다.",
        capabilities: {
          commandSupported: true,
          configDirSupported: false,
          profileDirSupported: true,
          profileDirEnv: "AGY_HOME",
          exactProfileDirRequired: true,
          argsSupported: false,
          envVarsSupported: true,
        },
        reservedEnvVars: ["AGY_HOME", "HOME", "PATH"],
        global: { command: null, configDir: null, args: [], env: {}, unsetEnv: [] },
        projectOverride: null,
        effective: { command: null, configDir: null, args: [], env: {}, unsetEnv: [] },
        accounts: [
          {
            id: "acc-agy-1",
            displayName: "구글 모의",
            profileIsolation: "isolated_dir",
            profileDir: "profiles/acc-agy-1",
            defaultProfileDir: "profiles/acc-agy-1",
            effectiveProfileDir: "profiles/acc-agy-1",
            exactProfileDirRequired: true,
          },
        ],
      },
    ],
  };
}

function renderSubject() {
  const qc = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const fakeClient = {
    providerAccounts: { update: mockUpdateAccount },
  };
  return render(
    <QueryClientProvider client={qc}>
      <ClientProvider client={fakeClient as never}>
        <ProviderRuntimeSettings />
      </ClientProvider>
    </QueryClientProvider>,
  );
}

describe("ProviderRuntimeSettings", () => {
  afterEach(() => {
    vi.clearAllMocks();
  });

  it("blocks reserved and secret env vars and disables unsupported or non-isolated fields", async () => {
    fetchHandler = (url) => {
      if (url.includes("/runtime-settings/validate")) {
        return new Response(
          JSON.stringify({
            valid: true,
            issues: [],
            host: { hostKind: "local_mac", hostId: "mac-test-1", supportsLocalPaths: true },
            project: null,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify(makeResponse()), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    };

    renderSubject();

    expect((await screen.findByTestId("runtime-host-badge")).textContent).toContain("로컬 Mac");
    expect((screen.getByTestId("runtime-config-dir-input") as HTMLInputElement).disabled).toBe(
      false,
    );
    expect((screen.getByTestId("runtime-args-input") as HTMLInputElement).disabled).toBe(false);

    fireEvent.change(screen.getByTestId("runtime-account-select"), {
      target: { value: "acc-host" },
    });
    expect((screen.getByTestId("runtime-account-dir-input") as HTMLInputElement).disabled).toBe(
      true,
    );

    fireEvent.click(screen.getByTestId("runtime-env-add-btn"));
    fireEvent.change(screen.getByTestId("runtime-env-key-input"), {
      target: { value: "CODEX_HOME" },
    });
    expect(screen.getByTestId("runtime-env-warning").textContent).toContain("예약 변수");
    expect((screen.getByTestId("runtime-env-confirm-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    fireEvent.change(screen.getByTestId("runtime-env-key-input"), {
      target: { value: "MY_API_KEY" },
    });
    expect(screen.getByTestId("runtime-env-warning").textContent).toContain("시크릿 보관함");
    expect(screen.queryByTestId("runtime-env-value-input")).toBeNull();
    expect((screen.getByTestId("runtime-env-confirm-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    fireEvent.change(screen.getByTestId("runtime-provider-select"), {
      target: { value: "agy" },
    });
    await waitFor(() => {
      expect((screen.getByTestId("runtime-config-dir-input") as HTMLInputElement).disabled).toBe(
        true,
      );
      expect((screen.getByTestId("runtime-args-input") as HTMLInputElement).disabled).toBe(true);
      expect((screen.getByTestId("runtime-account-dir-input") as HTMLInputElement).disabled).toBe(
        true,
      );
    });
  });

  it("shows server conflict issues, prevents saving, and sends host scope on reset", async () => {
    const deleteUrls: string[] = [];
    fetchHandler = (url, init) => {
      if (init?.method === "DELETE") {
        deleteUrls.push(url);
        return new Response(
          JSON.stringify({
            reset: true,
            host: { hostKind: "local_mac", hostId: "mac-test-1", supportsLocalPaths: true },
            project: null,
            provider: makeResponse().providers[0],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/runtime-settings/validate")) {
        return new Response(
          JSON.stringify({
            valid: false,
            issues: [
              {
                field: "accountDirs",
                code: "account_dir_conflict",
                message: "“개인” 계정과 폴더가 겹칩니다. 다른 경로를 지정하세요.",
                accountId: "acc-work",
                conflictingAccountId: "acc-personal",
              },
            ],
            host: { hostKind: "local_mac", hostId: "mac-test-1", supportsLocalPaths: true },
            project: null,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify(makeResponse()), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    };

    renderSubject();

    const dirInput = await screen.findByTestId("runtime-account-dir-input");
    fireEvent.change(dirInput, { target: { value: "profiles/acc-personal" } });

    await waitFor(() => {
      expect(screen.getByTestId("provider-runtime-accounts").textContent).toContain(
        "폴더가 겹칩니다",
      );
    });
    expect((screen.getByTestId("runtime-save-btn") as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByTestId("runtime-reset-btn"));
    await waitFor(() => {
      expect(deleteUrls.length).toBe(1);
    });
    expect(deleteUrls[0]).toContain("hostKind=local_mac");
    expect(deleteUrls[0]).toContain("hostId=mac-test-1");
  });
});

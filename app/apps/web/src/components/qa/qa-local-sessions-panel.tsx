import { skipToken, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import type { CreateQaBrowserSessionBody } from "@/lib/api/qa-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";

export interface QaLocalSessionsPanelProps {
  readonly projectId: string;
  readonly canMutate: boolean;
}

const qaBrowserSessionsQueryKey = ["qa", "local", "browser-sessions"] as const;
const qaMobileDevicesQueryKey = ["qa", "local", "mobile-devices"] as const;

export function QaLocalSessionsPanel({ projectId, canMutate }: QaLocalSessionsPanelProps) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const headlessBrowserCap = isCapabilityAvailable(capabilities, "qa.headless_browser");
  const mobileToolingCap = isCapabilityAvailable(capabilities, "qa.mobile_tooling");
  const iosInputCap = isCapabilityAvailable(capabilities, "qa.ios_simulator_input");

  const [urlInput, setUrlInput] = useState("");
  const [preset, setPreset] = useState<"desktop" | "iphone" | "android" | "tablet">("desktop");
  const [statusMessage, setStatusMessage] = useState<string | null>(null);

  const browserQuery = useQuery({
    queryKey: qaBrowserSessionsQueryKey,
    queryFn: headlessBrowserCap
      ? ({ signal }) => client.qa.listBrowserSessions({ signal })
      : skipToken,
    retry: false,
  });

  const devicesQuery = useQuery({
    queryKey: qaMobileDevicesQueryKey,
    queryFn: mobileToolingCap ? ({ signal }) => client.qa.listMobileDevices({ signal }) : skipToken,
    retry: false,
  });

  const createBrowser = headlessBrowserCap
    ? (body: CreateQaBrowserSessionBody) => client.qa.createBrowserSession(body)
    : null;
  const closeBrowser = headlessBrowserCap
    ? (sessionId: string) => client.qa.closeBrowserSession(sessionId)
    : null;

  const createMutation = useMutation({
    mutationFn: async () => {
      if (!createBrowser) throw new Error("QA browser is unavailable");
      return createBrowser({
        ...(urlInput.trim() ? { url: urlInput.trim() } : {}),
        preset,
        ...(projectId ? { projectId } : {}),
      });
    },
    onSuccess: async () => {
      setUrlInput("");
      setStatusMessage(null);
      await queryClient.invalidateQueries({ queryKey: qaBrowserSessionsQueryKey });
    },
    onError: (err) => setStatusMessage(err instanceof Error ? err.message : String(err)),
  });

  const closeMutation = useMutation({
    mutationFn: async (sessionId: string) => {
      if (!closeBrowser) throw new Error("QA browser is unavailable");
      return closeBrowser(sessionId);
    },
    onSuccess: async () => {
      setStatusMessage(null);
      await queryClient.invalidateQueries({ queryKey: qaBrowserSessionsQueryKey });
    },
    onError: (err) => setStatusMessage(err instanceof Error ? err.message : String(err)),
  });

  const browserData = headlessBrowserCap ? browserQuery.data : undefined;
  const devices = mobileToolingCap ? (devicesQuery.data?.devices ?? []) : [];
  const canCreateBrowser =
    canMutate && headlessBrowserCap && Boolean(browserData?.browserAvailable);

  return (
    <section
      data-testid="qa-local-sessions-panel"
      className="card space-y-3 p-4 text-xs text-foreground"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="t-ui font-semibold text-foreground">{t("qa.localSessions")}</p>
        <span
          data-testid="qa-local-browser-readiness"
          className="font-mono text-3xs text-muted-foreground"
        >
          cap={String(headlessBrowserCap)} · available=
          {String(Boolean(browserData?.browserAvailable))}
        </span>
      </div>

      {statusMessage && (
        <p
          role="status"
          data-testid="qa-local-status"
          className="rounded border border-[var(--line)] bg-[var(--sunk)] px-2.5 py-1.5"
        >
          {statusMessage}
        </p>
      )}

      {headlessBrowserCap && browserQuery.error ? (
        <p role="alert" data-testid="qa-local-browser-error" className="text-[var(--failed)]">
          {browserQuery.error instanceof Error
            ? browserQuery.error.message
            : String(browserQuery.error)}
        </p>
      ) : (
        <div className="space-y-2">
          {canMutate && (
            <form
              data-testid="qa-local-browser-create-form"
              className="flex flex-wrap items-center gap-2"
              onSubmit={(event) => {
                event.preventDefault();
                if (!canCreateBrowser) return;
                createMutation.mutate();
              }}
            >
              <Input
                aria-label="QA browser URL"
                data-testid="qa-local-browser-url-input"
                placeholder="http://127.0.0.1:..."
                value={urlInput}
                onChange={(e) => setUrlInput(e.target.value)}
                disabled={!canCreateBrowser || createMutation.isPending}
                className="min-w-0 flex-1"
              />
              <select
                aria-label="QA browser preset"
                data-testid="qa-local-browser-preset-select"
                value={preset}
                onChange={(e) =>
                  setPreset(e.target.value as "desktop" | "iphone" | "android" | "tablet")
                }
                disabled={!canCreateBrowser || createMutation.isPending}
                className="h-8 rounded-md border border-[var(--line)] bg-[var(--sunk)] px-2 text-xs"
              >
                <option value="desktop">desktop</option>
                <option value="iphone">iphone</option>
                <option value="android">android</option>
                <option value="tablet">tablet</option>
              </select>
              <Button
                type="submit"
                size="sm"
                variant="outline"
                data-testid="qa-local-browser-create-btn"
                disabled={!canCreateBrowser || createMutation.isPending}
              >
                {t("qa.createBrowserSession")}
              </Button>
            </form>
          )}

          {(browserData?.sessions.length ?? 0) === 0 ? (
            <p data-testid="qa-local-browser-empty" className="text-muted-foreground">
              {t("qa.browserSessionsEmpty")}
            </p>
          ) : (
            <ul data-testid="qa-local-browser-list" className="space-y-1.5">
              {browserData?.sessions.map((session) => (
                <li
                  key={session.sessionId}
                  data-testid={`qa-local-browser-session-${session.sessionId}`}
                  className="flex flex-wrap items-center justify-between gap-2 rounded border border-[var(--line)] bg-[var(--sunk)] px-2.5 py-2"
                >
                  <div className="min-w-0">
                    <div className="truncate font-medium text-foreground">
                      {session.title || session.url}
                    </div>
                    <div className="font-mono text-3xs text-muted-foreground">
                      {session.preset} ({session.width}x{session.height}) · consoleErr=
                      {session.consoleErrorCount} · netErr={session.networkErrorCount}
                    </div>
                  </div>
                  {canMutate && (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid={`qa-local-browser-close-${session.sessionId}`}
                      disabled={closeMutation.isPending}
                      onClick={() => closeMutation.mutate(session.sessionId)}
                    >
                      {t("qa.closeBrowserSession")}
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}

      <div className="border-t border-[var(--line)] pt-3 space-y-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p className="t-ui font-semibold text-foreground">{t("qa.localDevices")}</p>
          <span
            data-testid="qa-local-devices-readiness"
            className="font-mono text-3xs text-muted-foreground"
          >
            mobile={String(mobileToolingCap)} · iosInput={String(iosInputCap)}
          </span>
        </div>

        {mobileToolingCap && devicesQuery.error ? (
          <p role="alert" data-testid="qa-local-devices-error" className="text-[var(--failed)]">
            {devicesQuery.error instanceof Error
              ? devicesQuery.error.message
              : String(devicesQuery.error)}
          </p>
        ) : devices.length === 0 ? (
          <p data-testid="qa-local-devices-empty" className="text-muted-foreground">
            {t("qa.localDevicesEmpty")}
          </p>
        ) : (
          <ul data-testid="qa-local-devices-list" className="space-y-1.5">
            {devices.map((device) => (
              <li
                key={`${device.platform}:${device.deviceId}`}
                data-testid={`qa-local-device-${device.platform}-${device.deviceId}`}
                className="flex flex-wrap items-center justify-between gap-2 rounded border border-[var(--line)] bg-[var(--sunk)] px-2.5 py-2"
              >
                <div className="min-w-0">
                  <div className="font-medium text-foreground">
                    {device.name} ({device.platform})
                  </div>
                  <div className="font-mono text-3xs text-muted-foreground">
                    {device.deviceId} · {device.state}
                  </div>
                  {device.canBoot === false && device.bootBlockedReason && (
                    <div
                      data-testid={`qa-local-device-boot-blocked-${device.platform}-${device.deviceId}`}
                      className="mt-0.5 text-3xs text-[var(--needs)]"
                    >
                      {device.bootBlockedReason}
                    </div>
                  )}
                </div>
                <span className="font-mono text-3xs text-muted-foreground">
                  {device.canBoot === false
                    ? "boot:blocked"
                    : device.canTouch && (device.platform !== "ios" || iosInputCap)
                      ? "touch:ready"
                      : `touch:blocked${device.touchBlockedReason ? ` (${device.touchBlockedReason})` : ""}`}
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}

import type { NetworkStatus } from "@codeden/contracts";
import { useLayoutEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import {
  openPersonalDevices,
  personalStyleDevices,
  StyleSessionEnded,
  StyleUnavailable,
} from "@/lib/api/personal-reply-style";
import { useI18n } from "@/lib/i18n";
import { StyleRetry, usePersonalStyleScope } from "./personal-reply-style";
import { SettingRow, SettingsSection } from "./settings-ui";

export function PersonalStyleDevices({ status }: { status: NetworkStatus }) {
  const scope = usePersonalStyleScope();
  const devices = personalStyleDevices(status);
  if (!scope || !devices.length) return null;
  const ids = devices.map((d) => [d.id, d.createdAt, d.platform, d.label]);
  return <AccessList key={JSON.stringify([scope, ids])} initialStatus={status} />;
}

type AccessSession = Awaited<ReturnType<typeof openPersonalDevices>>;
function AccessList({ initialStatus }: { initialStatus: NetworkStatus }) {
  const [status] = useState(initialStatus);
  const [rows, setRows] = useState<AccessSession["rows"]>([]);
  const [pending, setPending] = useState(false);
  const [confirm, setConfirm] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [reload, setReload] = useState(0);
  const session = useRef<AccessSession | null>(null);
  const client = useClient();
  const { lang, t } = useI18n();
  useLayoutEffect(() => {
    const controller = new AbortController();
    async function read() {
      const getStatus = () => client.network.status();
      const active = reload === 0 ? status : await getStatus();
      return openPersonalDevices(active, getStatus, controller.signal);
    }
    void read()
      .then((current) => {
        if (controller.signal.aborted) return;
        setFailed(false);
        setPending(false);
        session.current = current;
        setRows(current.rows.map((row) => ({ ...row })));
      })
      .catch((error) => {
        if (controller.signal.aborted) return;
        setPending(false);
        if (error instanceof StyleSessionEnded) setFailed(false);
        setRows([]);
      });
    return () => {
      controller.abort();
      session.current = null;
    };
  }, [client, status, reload]);

  async function change(id: string, allowed: boolean) {
    const current = session.current;
    if (!current || pending) return;
    session.current = null;
    setPending(true);
    setConfirm(null);
    try {
      setRows(await current.change(id, allowed));
      session.current = current;
    } catch (error) {
      if (error instanceof StyleSessionEnded || error instanceof StyleUnavailable) setRows([]);
      setFailed(!(error instanceof StyleSessionEnded));
    } finally {
      setPending(false);
    }
  }

  if (!rows.length && !failed) return null;
  return (
    <SettingsSection
      title={t("settings.personalStyle.devices")}
      description={t("settings.personalStyle.devicesHelp")}
    >
      {failed && (
        <StyleRetry
          reason="accessFailed"
          pending={pending}
          retry={() => {
            setPending(true);
            setReload((n) => n + 1);
          }}
        />
      )}
      {rows.map(({ device, allowed }) => (
        <SettingRow
          key={device.id}
          stacked
          label={device.label.trim() || device.platform || ""}
          help={t("settings.personalStyle.paired", {
            time: new Date(device.createdAt).toLocaleString(lang),
          })}
        >
          {!failed && (
            <div className="flex flex-wrap items-center gap-[var(--s2u)]">
              {confirm === device.id && !allowed ? (
                <>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={() => setConfirm(null)}
                  >
                    {t("settings.personalStyle.cancel")}
                  </Button>
                  <Button type="button" size="sm" onClick={() => void change(device.id, true)}>
                    {t("settings.personalStyle.confirmAccess")}
                  </Button>
                </>
              ) : (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={pending}
                  onClick={() => (allowed ? void change(device.id, false) : setConfirm(device.id))}
                >
                  {t(allowed ? "settings.personalStyle.block" : "settings.personalStyle.allow")}
                </Button>
              )}
            </div>
          )}
        </SettingRow>
      ))}
    </SettingsSection>
  );
}

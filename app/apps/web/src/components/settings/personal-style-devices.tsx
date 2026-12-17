import type { NetworkStatus } from "@codeden/contracts";
import { useLayoutEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { openPersonalDevices, personalStyleDevices } from "@/lib/api/personal-reply-style";
import { useI18n } from "@/lib/i18n";
import { usePersonalStyleScope } from "./personal-reply-style";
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
  const session = useRef<AccessSession | null>(null);
  const client = useClient();
  const { lang, t } = useI18n();
  useLayoutEffect(() => {
    const controller = new AbortController();
    void openPersonalDevices(status, () => client.network.status(), controller.signal)
      .then((current) => {
        if (controller.signal.aborted) return;
        session.current = current;
        setRows(current.rows.map((row) => ({ ...row })));
      })
      .catch(() => {
        if (!controller.signal.aborted) setRows([]);
      });
    return () => {
      controller.abort();
      session.current = null;
    };
  }, [client, status]);

  async function change(id: string, allowed: boolean) {
    const current = session.current;
    if (!current || pending) return;
    session.current = null;
    setPending(true);
    setConfirm(null);
    try {
      setRows(await current.change(id, allowed));
      session.current = current;
    } catch {
      setRows([]);
    } finally {
      setPending(false);
    }
  }

  if (!rows.length) return null;
  return (
    <SettingsSection
      title={t("settings.personalStyle.devices")}
      description={t("settings.personalStyle.devicesHelp")}
    >
      {rows.map(({ device, allowed }) => (
        <SettingRow
          key={device.id}
          stacked
          label={device.label.trim() || device.platform || ""}
          help={t("settings.personalStyle.paired", {
            time: new Date(device.createdAt).toLocaleString(lang),
          })}
        >
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            {confirm === device.id && !allowed ? (
              <>
                <Button type="button" size="sm" variant="outline" onClick={() => setConfirm(null)}>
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
        </SettingRow>
      ))}
    </SettingsSection>
  );
}

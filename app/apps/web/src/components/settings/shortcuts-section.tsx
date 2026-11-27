import { useState } from "react";
import { useI18n } from "@/lib/i18n";
import { formatComboParts, isMacPlatform, SHORTCUTS } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";

const GROUPS = ["General", "Navigation", "Panels", "Composer"] as const;

export function SettingsShortcuts() {
  const { t } = useI18n();
  const detectedMac = isMacPlatform();
  const [previewMac, setPreviewMac] = useState<boolean>(detectedMac);
  const activeOsLabel = detectedMac ? t("shortcuts.osMac") : t("shortcuts.osOther");
  const previewOsLabel = previewMac ? t("shortcuts.osMac") : t("shortcuts.osOther");

  return (
    <div className="space-y-6" data-testid="settings-shortcuts">
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-2.5">
        <div className="min-w-0 space-y-0.5">
          <p className="t-2xs font-medium text-foreground" data-testid="shortcuts-active-os">
            {t("shortcuts.activeOs", { os: activeOsLabel })}
          </p>
          {previewMac !== detectedMac && (
            <p className="t-3xs ink3" data-testid="shortcuts-preview-notice">
              {t("shortcuts.previewNotice", { os: previewOsLabel })}
            </p>
          )}
        </div>
        <fieldset
          aria-label={t("shortcuts.osToggleLabel")}
          className="inline-flex items-center rounded-[var(--r-md,9px)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] p-0.5"
        >
          <button
            type="button"
            data-testid="shortcuts-os-mac"
            aria-pressed={previewMac}
            onClick={() => setPreviewMac(true)}
            className={cn(
              "rounded-[calc(var(--r-md,9px)-2px)] px-2.5 py-1 t-3xs font-medium transition-colors",
              previewMac
                ? "bg-[var(--s1,var(--background))] text-foreground shadow-xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {t("shortcuts.osMac")}
          </button>
          <button
            type="button"
            data-testid="shortcuts-os-other"
            aria-pressed={!previewMac}
            onClick={() => setPreviewMac(false)}
            className={cn(
              "rounded-[calc(var(--r-md,9px)-2px)] px-2.5 py-1 t-3xs font-medium transition-colors",
              !previewMac
                ? "bg-[var(--s1,var(--background))] text-foreground shadow-xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {t("shortcuts.osOther")}
          </button>
        </fieldset>
      </div>

      <div className="grid gap-6 sm:grid-cols-2">
        {GROUPS.map((group) => {
          const items = SHORTCUTS.filter((shortcut) => shortcut.group === group);
          return (
            <section key={group} className="min-w-0">
              <h2 className="t-3xs caps ink4 mb-2.5 px-1">{t(`shortcuts.group.${group}`)}</h2>
              <div className="lst">
                <table className="dt">
                  <thead>
                    <tr>
                      <th scope="col">{t("shortcuts.colAction")}</th>
                      <th scope="col" className="text-right">
                        {t("shortcuts.colShortcut")}
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {items.map((item) => (
                      <tr key={item.id}>
                        <td className="!whitespace-normal text-foreground/90">
                          {t(`shortcuts.item.${item.id}`)}
                        </td>
                        <td className="num">
                          <span className="inline-flex items-center justify-end gap-1">
                            {formatComboParts(item.combo, { mac: previewMac }).map((keycap) => (
                              <kbd key={`${item.id}-${keycap}`} className="kbd">
                                {keycap}
                              </kbd>
                            ))}
                          </span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </section>
          );
        })}
      </div>
      <p className="t-2xs ink3">{t("shortcuts.footnote")}</p>
    </div>
  );
}

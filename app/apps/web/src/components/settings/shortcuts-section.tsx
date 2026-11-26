import { useI18n } from "@/lib/i18n";
import { formatCombo, SHORTCUTS } from "@/lib/shortcuts";

const GROUPS = ["General", "Navigation", "Panels", "Composer"] as const;

export function SettingsShortcuts() {
  const { t } = useI18n();
  return (
    <div className="space-y-6" data-testid="settings-shortcuts">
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
                            {formatCombo(item.combo)
                              .split(" ")
                              .map((keycap) => (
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

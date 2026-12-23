import { countResponseStyleChars } from "@codeden/contracts";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Well } from "@/components/ui/card";
import { Textarea } from "@/components/ui/textarea";
import { RESPONSE_STYLE_MAX_CUSTOM_CHARS, type ResponseStylePreset } from "@/generated/contracts";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { PersonalReplyStyleSettings } from "./personal-reply-style";
import { Segmented, SettingRow, SettingsSection, useSettings } from "./settings-ui";

const PRESETS: readonly {
  value: ResponseStylePreset;
  labelKey: MessageKey;
  descKey: MessageKey;
  exampleKey?: MessageKey;
}[] = [
  {
    value: "default",
    labelKey: "settings.responseStyle.preset.default.label",
    descKey: "settings.responseStyle.preset.default.desc",
    exampleKey: "settings.responseStyle.preset.default.example",
  },
  {
    value: "concise",
    labelKey: "settings.responseStyle.preset.concise.label",
    descKey: "settings.responseStyle.preset.concise.desc",
    exampleKey: "settings.responseStyle.preset.concise.example",
  },
  {
    value: "friendly",
    labelKey: "settings.responseStyle.preset.friendly.label",
    descKey: "settings.responseStyle.preset.friendly.desc",
    exampleKey: "settings.responseStyle.preset.friendly.example",
  },
  {
    value: "custom",
    labelKey: "settings.responseStyle.preset.custom.label",
    descKey: "settings.responseStyle.preset.custom.desc",
  },
  {
    value: "none",
    labelKey: "settings.responseStyle.preset.none.label",
    descKey: "settings.responseStyle.preset.none.desc",
  },
];

export function ResponseStyleSettingsSection() {
  const { settings, update, updateAsync, isPending } = useSettings();
  const { t } = useI18n();
  const style = settings.responseStyle;
  const [draft, setDraft] = useState<string | null>(null);
  const [showCustomEditor, setShowCustomEditor] = useState(false);

  const isCustomOpen = style.preset === "custom" || showCustomEditor;
  const selectedPreset: ResponseStylePreset = isCustomOpen ? "custom" : style.preset;
  const customDraft = draft ?? style.customText;
  const trimmedDraft = customDraft.trim();
  const activePreset = PRESETS.find((p) => p.value === selectedPreset) ?? PRESETS[0];
  const presetOptions = PRESETS.map((p) => ({ value: p.value, label: t(p.labelKey) }));
  const charCount = countResponseStyleChars(customDraft);
  const overLimit = charCount > RESPONSE_STYLE_MAX_CUSTOM_CHARS;
  const canSave =
    !isPending &&
    !overLimit &&
    trimmedDraft.length > 0 &&
    (style.preset === "custom" ? trimmedDraft !== style.customText.trim() : true);

  const inUse =
    style.preset === selectedPreset &&
    (selectedPreset !== "custom" || trimmedDraft === style.customText.trim());

  const handleSelectPreset = (preset: ResponseStylePreset) => {
    if (preset === "custom") {
      if (style.customText.trim().length > 0) {
        setShowCustomEditor(false);
        setDraft(null);
        update({ responseStyle: { preset: "custom" } });
      } else {
        setShowCustomEditor(true);
      }
      return;
    }
    setShowCustomEditor(false);
    setDraft(null);
    update({ responseStyle: { preset } });
  };

  const handleSaveCustom = () => {
    void updateAsync({ responseStyle: { preset: "custom", customText: trimmedDraft } })
      .then(() => {
        setDraft(null);
        setShowCustomEditor(false);
      })
      .catch(() => {});
  };

  return (
    <SettingsSection
      title={t("settings.responseStyle.title")}
      description={t("settings.responseStyle.desc")}
      testId="response-style-section"
    >
      <SettingRow
        label={t("settings.responseStyle.presetLabel")}
        help={
          <span data-testid="response-style-preset-description">
            {activePreset ? t(activePreset.descKey) : ""}
          </span>
        }
        stacked
      >
        <Segmented<ResponseStylePreset>
          testId="response-style-preset-selector"
          value={selectedPreset}
          onChange={handleSelectPreset}
          options={presetOptions}
          wrap
        />
        {inUse && selectedPreset !== "none" ? (
          <p className="t-2xs ink3 mt-[var(--s2u)]" data-testid="response-style-in-use">
            {t("settings.responseStyle.inUse")}
          </p>
        ) : null}
      </SettingRow>
      {activePreset?.exampleKey ? (
        <SettingRow
          label={t("settings.responseStyle.exampleLabel")}
          help={t("settings.responseStyle.exampleHelp")}
          stacked
        >
          <Well data-testid="response-style-example">
            <p className="t-body leading-relaxed text-foreground">{t(activePreset.exampleKey)}</p>
          </Well>
        </SettingRow>
      ) : null}
      {isCustomOpen && (
        <SettingRow
          label={t("settings.responseStyle.customLabel")}
          help={t("settings.responseStyle.customHelp")}
          stacked
        >
          <div className="space-y-2.5">
            <Textarea
              data-testid="response-style-custom-textarea"
              aria-label={t("settings.responseStyle.customLabel")}
              aria-invalid={overLimit}
              rows={4}
              value={customDraft}
              onChange={(e) => setDraft(e.target.value)}
              placeholder={t("settings.responseStyle.customPlaceholder")}
            />
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span
                data-testid="response-style-char-count"
                className={overLimit ? "text-2xs text-[var(--failed)]" : "text-2xs ink3"}
              >
                {overLimit
                  ? t("settings.responseStyle.customOverLimit", {
                      max: RESPONSE_STYLE_MAX_CUSTOM_CHARS,
                    })
                  : t("settings.responseStyle.customCharCount", {
                      count: charCount,
                      max: RESPONSE_STYLE_MAX_CUSTOM_CHARS,
                    })}
              </span>
              <Button
                type="button"
                size="sm"
                data-testid="response-style-save-button"
                disabled={!canSave}
                onClick={handleSaveCustom}
              >
                {isPending
                  ? t("settings.responseStyle.saving")
                  : t("settings.responseStyle.saveButton")}
              </Button>
            </div>
          </div>
        </SettingRow>
      )}
      <PersonalReplyStyleSettings />
    </SettingsSection>
  );
}

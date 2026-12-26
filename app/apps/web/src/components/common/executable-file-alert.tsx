import { NaraAlert } from "@/components/nara";
import { useI18n } from "@/lib/i18n";
import { useViewport } from "@/lib/viewport";

export function ExecutableFileAlert({
  open,
  fileName,
  onClose,
  onViewContent,
}: {
  open: boolean;
  fileName: string | null;
  onClose: () => void;
  onViewContent?: () => void;
}) {
  const { t } = useI18n();
  const { phone } = useViewport();
  if (!open || !fileName) return null;

  const title = t(
    phone ? "thread.files.execAlertTitleMobile" : "thread.files.execAlertTitleDesktop",
  );
  const description = t(
    phone ? "thread.files.execAlertBodyMobile" : "thread.files.execAlertBodyDesktop",
    { name: fileName },
  );

  const actions = [
    { label: t("thread.files.close"), onSelect: onClose },
    ...(onViewContent
      ? [
          {
            label: t("thread.files.viewContent"),
            primary: true,
            onSelect: () => {
              onClose();
              onViewContent();
            },
          },
        ]
      : []),
  ];

  return (
    <NaraAlert
      open
      allowOverSheet
      title={title}
      description={description}
      onClose={onClose}
      actions={actions}
    />
  );
}

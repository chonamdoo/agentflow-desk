import { useQuery } from "@tanstack/react-query";
import {
  AlertTriangle,
  CheckCircle2,
  Download,
  FileCheck2,
  RefreshCw,
  ShieldAlert,
} from "lucide-react";
import { type ChangeEvent, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { ApiRequestError } from "@/lib/api/http";
import type { StudioBackupVerificationResult, StudiosApi } from "@/lib/api/studios-api";
import {
  MAX_BACKUP_HTTP_BODY_BYTES,
  type StudioBackupManifest,
  StudioBackupManifestSchema,
  type StudioBackupVerificationError,
  utf8ByteLength,
} from "@/lib/api/studios-wire";
import { useI18n } from "@/lib/i18n";
import { formatBytes } from "./studio-session-view";

export interface StudioBackupDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  studiosApi: Pick<StudiosApi, "getStudioBackupManifest" | "verifyStudioBackup">;
  canVerifyBackup: boolean;
}

const BACKUP_ERROR_LABELS_KO: Record<string, string> = {
  invalid_schema: "지원하지 않는 백업 스키마입니다.",
  count_mismatch: "선언된 파일 수와 실제 파일 목록 수가 다릅니다.",
  path_escape: "허용 범위를 벗어난 파일 경로가 포함되어 있습니다.",
  scope_violation: "스튜디오 범위 밖의 파일 경로가 포함되어 있습니다.",
  duplicate_path: "중복된 파일 경로가 있습니다.",
  unsorted_manifest: "파일 목록이 경로 오름차순으로 정렬되지 않았습니다.",
  invalid_base64: "파일 본문의 Base64 인코딩이 손상되었습니다.",
  size_mismatch: "선언된 파일 크기와 실제 크기가 다릅니다.",
  file_sha256_mismatch: "파일 내용의 SHA-256 해시가 일치하지 않습니다.",
  total_bytes_mismatch: "전체 바이트 합계가 일치하지 않습니다.",
  manifest_sha256_mismatch: "매니페스트 전체 해시가 변조되었거나 일치하지 않습니다.",
  missing_catalog: "필수 catalog.json 파일이 누락되었습니다.",
  invalid_catalog: "catalog.json 형식이 올바르지 않습니다.",
  missing_referenced_file: "카탈로그가 참조하는 파일이 누락되었습니다.",
  referenced_file_sha256_mismatch: "카탈로그에 기록된 파일 해시와 일치하지 않습니다.",
  invalid_recipes: "bot-recipes.json 형식이 올바르지 않습니다.",
  unreferenced_file: "카탈로그에 등록되지 않은 파일이 포함되어 있습니다.",
};

const BACKUP_ERROR_LABELS_EN: Record<string, string> = {
  invalid_schema: "Unsupported backup manifest schema.",
  count_mismatch: "Declared file count does not match the file list.",
  path_escape: "A file path escapes the allowed backup directory.",
  scope_violation: "A file path violates the declared studio scope.",
  duplicate_path: "Duplicate file path found in manifest.",
  unsorted_manifest: "Files are not sorted in ascending path order.",
  invalid_base64: "Invalid Base64 file content.",
  size_mismatch: "Declared file size does not match decoded bytes.",
  file_sha256_mismatch: "File content SHA-256 checksum mismatch.",
  total_bytes_mismatch: "Declared total byte size does not match.",
  manifest_sha256_mismatch: "Manifest SHA-256 checksum mismatch.",
  missing_catalog: "Required catalog.json file is missing.",
  invalid_catalog: "Invalid catalog.json structure.",
  missing_referenced_file: "A file referenced by catalog.json is missing.",
  referenced_file_sha256_mismatch: "A referenced file checksum does not match catalog.json.",
  invalid_recipes: "Invalid bot-recipes.json structure.",
  unreferenced_file: "An unreferenced file is present in the backup.",
};

function formatVerificationError(error: StudioBackupVerificationError, lang: "ko" | "en"): string {
  const table = lang === "ko" ? BACKUP_ERROR_LABELS_KO : BACKUP_ERROR_LABELS_EN;
  return table[error.code] ?? error.message;
}

function StudioBackupDialogBody({
  studiosApi,
  canVerifyBackup,
}: Pick<StudioBackupDialogProps, "studiosApi" | "canVerifyBackup">) {
  const { t, lang } = useI18n();
  const manifestQuery = useQuery({
    queryKey: ["studios", "backup-manifest"],
    queryFn: ({ signal }) => studiosApi.getStudioBackupManifest(signal),
    retry: false,
    staleTime: 0,
  });

  const [selectedFileName, setSelectedFileName] = useState<string | null>(null);
  const [selectedFileBytes, setSelectedFileBytes] = useState<number>(0);
  const [parsedManifest, setParsedManifest] = useState<StudioBackupManifest | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);

  const [verifying, setVerifying] = useState(false);
  const [verifyResult, setVerifyResult] = useState<StudioBackupVerificationResult | null>(null);
  const [verifyError, setVerifyError] = useState<string | null>(null);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const fileSelectionIdRef = useRef(0);

  const manifestData = manifestQuery.data ?? null;
  const manifestError = manifestQuery.isError
    ? manifestQuery.error instanceof ApiRequestError && manifestQuery.error.status === 403
      ? t("studios.backup.forbidden")
      : t("studios.backup.manifestError")
    : null;

  const handleDownloadInventory = () => {
    if (!manifestData) return;
    const blob = new Blob([`${JSON.stringify(manifestData, null, 2)}\n`], {
      type: "application/json",
    });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = `studio-backup-inventory-${manifestData.bundle.generatedAt.slice(0, 10)}.json`;
    link.click();
    URL.revokeObjectURL(url);
  };

  const handleFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    if (verifying) return;
    const selectionId = fileSelectionIdRef.current + 1;
    fileSelectionIdRef.current = selectionId;
    const file = event.target.files?.[0];
    event.target.value = "";
    setVerifyResult(null);
    setVerifyError(null);
    setFileError(null);
    setParsedManifest(null);

    if (!file) {
      setSelectedFileName(null);
      setSelectedFileBytes(0);
      return;
    }

    setSelectedFileName(file.name);
    setSelectedFileBytes(file.size);

    if (file.size > MAX_BACKUP_HTTP_BODY_BYTES) {
      setFileError(t("studios.backup.tooLarge"));
      return;
    }

    let rawText: string;
    try {
      rawText = await file.text();
    } catch {
      if (selectionId !== fileSelectionIdRef.current) return;
      setFileError(t("studios.backup.invalidJson"));
      return;
    }

    if (selectionId !== fileSelectionIdRef.current) return;

    if (utf8ByteLength(rawText) > MAX_BACKUP_HTTP_BODY_BYTES) {
      setFileError(t("studios.backup.tooLarge"));
      return;
    }

    let jsonValue: unknown;
    try {
      jsonValue = JSON.parse(rawText);
    } catch {
      setFileError(t("studios.backup.invalidJson"));
      return;
    }

    const parsed = StudioBackupManifestSchema.safeParse(jsonValue);
    if (!parsed.success) {
      const hasPathEscape = parsed.error.issues.some((issue) =>
        issue.message.includes("relative path"),
      );
      setFileError(
        hasPathEscape
          ? formatVerificationError({ code: "path_escape", message: "" }, lang)
          : t("studios.backup.invalidStructure"),
      );
      return;
    }

    const serializedSize = utf8ByteLength(JSON.stringify(parsed.data));
    if (serializedSize > MAX_BACKUP_HTTP_BODY_BYTES) {
      setFileError(t("studios.backup.tooLarge"));
      return;
    }

    setParsedManifest(parsed.data);
  };

  const handleVerify = async () => {
    if (!canVerifyBackup || !parsedManifest || verifying) return;
    setVerifying(true);
    setVerifyError(null);
    setVerifyResult(null);
    try {
      const result = await studiosApi.verifyStudioBackup(parsedManifest);
      setVerifyResult(result);
    } catch (error) {
      if (error instanceof ApiRequestError) {
        if (error.status === 413 || error.code === "payload_too_large") {
          setVerifyError(t("studios.backup.tooLarge"));
        } else if (error.status === 403) {
          setVerifyError(t("studios.backup.forbidden"));
        } else if (
          error.code === "capability_unavailable" ||
          error.status === 501 ||
          error.status === 503
        ) {
          setVerifyError(t("studios.backup.verifyUnavailable"));
        } else {
          setVerifyError(t("studios.backup.verifyFailed"));
        }
      } else {
        setVerifyError(t("studios.backup.verifyFailed"));
      }
    } finally {
      setVerifying(false);
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <section
        data-testid="studio-backup-inventory-section"
        className="flex flex-col gap-3 rounded-[var(--r-lg)] border border-border bg-card p-3.5"
      >
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-xs font-semibold text-foreground">
            {t("studios.backup.manifestHeading")}
          </h3>
          <Button
            type="button"
            size="xs"
            variant="outline"
            data-testid="studio-backup-manifest-refresh"
            disabled={manifestQuery.isFetching}
            onClick={() => void manifestQuery.refetch()}
          >
            <RefreshCw className="size-3" />
            {t("studios.backup.manifest")}
          </Button>
        </div>

        {manifestQuery.isLoading ? (
          <p className="text-xs text-muted-foreground">{t("studios.backup.manifestLoading")}</p>
        ) : manifestError ? (
          <div
            role="alert"
            data-testid="studio-backup-manifest-error"
            className="flex items-center justify-between gap-2 rounded-[var(--r-md)] border border-status-failed/40 bg-status-failed/10 px-3 py-2 text-xs text-status-failed"
          >
            <span>{manifestError}</span>
            <Button
              type="button"
              size="xs"
              variant="outline"
              onClick={() => void manifestQuery.refetch()}
            >
              {t("studios.page.retry")}
            </Button>
          </div>
        ) : manifestData ? (
          <div className="flex flex-col gap-2 text-xs">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span data-testid="studio-backup-manifest-count" className="font-medium">
                {t("studios.backup.manifestCount", {
                  count: manifestData.bundle.studios.length,
                })}
              </span>
              <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                {t("studios.backup.manifestGeneratedAt", {
                  time: manifestData.bundle.generatedAt,
                })}
              </span>
            </div>
            <p className="text-[length:var(--t-2xs)] text-muted-foreground">
              {t("studios.backup.inventoryNote")}
            </p>
            <div>
              <Button
                type="button"
                size="xs"
                variant="outline"
                data-testid="studio-backup-download-inventory"
                onClick={handleDownloadInventory}
              >
                <Download className="size-3" />
                {t("studios.backup.downloadInventory")}
              </Button>
            </div>
          </div>
        ) : null}
      </section>

      <section
        data-testid="studio-backup-verify-section"
        className="flex flex-col gap-3 rounded-[var(--r-lg)] border border-border bg-card p-3.5"
      >
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-xs font-semibold text-foreground">
            {t("studios.backup.verifyHeading")}
          </h3>
          {!canVerifyBackup && (
            <span
              data-testid="studio-backup-verify-unavailable-badge"
              className="rounded-full bg-[var(--s2)] px-2 py-0.5 text-[length:var(--t-2xs)] text-muted-foreground"
            >
              {t("studios.unavailable")}
            </span>
          )}
        </div>

        {!canVerifyBackup ? (
          <p
            data-testid="studio-backup-verify-unavailable"
            className="rounded-[var(--r-md)] bg-[var(--sunk)] px-3 py-2 text-xs text-muted-foreground"
          >
            {t("studios.backup.verifyUnavailable")}
          </p>
        ) : (
          <>
            <div className="flex flex-wrap items-center gap-2">
              <input
                ref={fileInputRef}
                type="file"
                accept="application/json,.json"
                aria-label={t("studios.backup.selectFile")}
                data-testid="studio-backup-file-input"
                disabled={verifying}
                onChange={(event) => {
                  void handleFileChange(event);
                }}
                className="block w-full text-xs text-muted-foreground file:mr-3 file:rounded-[var(--r-md)] file:border file:border-border file:bg-[var(--s2)] file:px-3 file:py-1 file:text-xs file:font-medium file:text-foreground disabled:opacity-50"
              />
            </div>

            {selectedFileName && (
              <p
                data-testid="studio-backup-selected-file"
                className="text-xs text-muted-foreground"
              >
                {t("studios.backup.selectedFile", {
                  name: selectedFileName,
                  size: formatBytes(selectedFileBytes),
                })}
              </p>
            )}

            {fileError && (
              <p
                role="alert"
                data-testid="studio-backup-file-error"
                className="rounded-[var(--r-md)] border border-status-failed/40 bg-status-failed/10 px-3 py-2 text-xs text-status-failed"
              >
                {fileError}
              </p>
            )}

            {verifyError && (
              <p
                role="alert"
                data-testid="studio-backup-verify-error"
                className="rounded-[var(--r-md)] border border-status-failed/40 bg-status-failed/10 px-3 py-2 text-xs text-status-failed"
              >
                {verifyError}
              </p>
            )}

            <div className="flex justify-end">
              <Button
                type="button"
                size="sm"
                data-testid="studio-backup-verify-submit"
                disabled={!parsedManifest || verifying}
                onClick={() => {
                  void handleVerify();
                }}
              >
                <FileCheck2 className="size-3.5" />
                {verifying ? t("studios.backup.verifying") : t("studios.backup.verify")}
              </Button>
            </div>

            {verifyResult?.verification.valid && (
              <div
                data-testid="studio-backup-verify-valid"
                className="flex flex-col gap-1.5 rounded-[var(--r-md)] border border-status-done/40 bg-status-done/10 p-3 text-xs"
              >
                <div className="flex items-center gap-1.5 font-semibold text-status-done">
                  <CheckCircle2 className="size-4" />
                  <span>{t("studios.backup.valid")}</span>
                </div>
                <p className="text-foreground">
                  {t("studios.backup.validSummary", {
                    count: verifyResult.verification.verifiedFileCount,
                    bytes: formatBytes(verifyResult.verification.totalBytes),
                  })}
                </p>
                {verifyResult.verification.manifestSha256 && (
                  <p className="break-all font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                    SHA-256: {verifyResult.verification.manifestSha256}
                  </p>
                )}
              </div>
            )}

            {verifyResult && !verifyResult.verification.valid && (
              <div
                role="alert"
                data-testid="studio-backup-verify-invalid"
                className="flex flex-col gap-2 rounded-[var(--r-md)] border border-status-waiting/50 bg-status-waiting/10 p-3 text-xs"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5 font-semibold text-status-waiting">
                    <AlertTriangle className="size-4" />
                    {t("studios.backup.invalid", {
                      count: verifyResult.verification.errors.length,
                    })}
                  </span>
                  <span className="text-muted-foreground">
                    {t("studios.backup.validSummary", {
                      count: verifyResult.verification.verifiedFileCount,
                      bytes: formatBytes(verifyResult.verification.totalBytes),
                    })}
                  </span>
                </div>
                <ul data-testid="studio-backup-verify-error-list" className="flex flex-col gap-1.5">
                  {verifyResult.verification.errors.map((err, idx) => (
                    <li
                      key={`${err.code}-${err.relativePath ?? idx}`}
                      className="flex items-start gap-2 rounded-[var(--r-sm)] bg-card/80 px-2.5 py-1.5"
                    >
                      <ShieldAlert className="mt-0.5 size-3.5 shrink-0 text-status-failed" />
                      <div className="min-w-0 flex-1">
                        {err.relativePath && (
                          <p className="truncate font-mono text-[length:var(--t-2xs)] font-medium text-foreground">
                            {err.relativePath}
                          </p>
                        )}
                        <p className="text-foreground">{formatVerificationError(err, lang)}</p>
                      </div>
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </>
        )}
      </section>
    </div>
  );
}

export function StudioBackupDialog({
  open,
  onOpenChange,
  studiosApi,
  canVerifyBackup,
}: StudioBackupDialogProps) {
  const { t } = useI18n();
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent data-testid="studio-backup-dialog" className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{t("studios.backup.title")}</DialogTitle>
          <DialogDescription>{t("studios.backup.description")}</DialogDescription>
        </DialogHeader>
        {open ? (
          <StudioBackupDialogBody studiosApi={studiosApi} canVerifyBackup={canVerifyBackup} />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

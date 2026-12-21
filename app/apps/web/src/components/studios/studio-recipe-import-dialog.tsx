import { AlertTriangle, CheckCircle2, Upload } from "lucide-react";
import { type ChangeEvent, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { StudiosApi } from "@/lib/api/studios-api";
import { type ImportableStudioRecipe, pickImportableRecipeFields } from "@/lib/api/studios-wire";
import { useI18n } from "@/lib/i18n";
import type { StudioBotRecipeCard } from "./studio-hub";

export interface StudioRecipeImportDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  studiosApi: Pick<StudiosApi, "importStudioRecipe">;
  existingRecipes: readonly StudioBotRecipeCard[];
  readOnly?: boolean;
  onImported?: () => void | Promise<void>;
}

function StudioRecipeImportDialogBody({
  studiosApi,
  existingRecipes,
  readOnly = false,
  onImported,
}: Omit<StudioRecipeImportDialogProps, "open" | "onOpenChange">) {
  const { t } = useI18n();
  const [rawJson, setRawJson] = useState("");
  const [overwriteConfirmed, setOverwriteConfirmed] = useState(false);
  const [importing, setImporting] = useState(false);
  const [importError, setImportError] = useState<string | null>(null);
  const [importedName, setImportedName] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const parsedState = useMemo((): {
    recipe: ImportableStudioRecipe | null;
    parseError: string | null;
  } => {
    const trimmed = rawJson.trim();
    if (!trimmed) {
      return { recipe: null, parseError: null };
    }
    let jsonValue: unknown;
    try {
      jsonValue = JSON.parse(trimmed);
    } catch {
      return { recipe: null, parseError: t("studios.recipes.invalidJson") };
    }
    try {
      const recipe = pickImportableRecipeFields(jsonValue);
      return { recipe, parseError: null };
    } catch {
      return { recipe: null, parseError: t("studios.recipes.invalidSchema") };
    }
  }, [rawJson, t]);

  const conflictingRecipe = useMemo(() => {
    const targetId = parsedState.recipe?.recipeId;
    if (!targetId) return null;
    return existingRecipes.find((item) => item.id === targetId) ?? null;
  }, [existingRecipes, parsedState.recipe]);

  const handleFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    setImportError(null);
    setImportedName(null);
    setOverwriteConfirmed(false);
    try {
      const text = await file.text();
      setRawJson(text);
    } catch {
      setImportError(t("studios.recipes.invalidJson"));
    }
  };

  const handleImport = async () => {
    if (!parsedState.recipe || importing || readOnly) return;
    if (conflictingRecipe && !overwriteConfirmed) return;
    setImporting(true);
    setImportError(null);
    setImportedName(null);
    try {
      const response = await studiosApi.importStudioRecipe(parsedState.recipe);
      const savedName = response.recipe.name || parsedState.recipe.name;
      setImportedName(savedName);
      await onImported?.();
    } catch (error) {
      setImportError(
        error instanceof Error && error.message ? error.message : t("studios.recipes.importFailed"),
      );
    } finally {
      setImporting(false);
    }
  };

  const canSubmit =
    Boolean(parsedState.recipe) &&
    !importing &&
    !readOnly &&
    !importedName &&
    (!conflictingRecipe || overwriteConfirmed);

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-col gap-1">
        <label htmlFor="studio-recipe-import-file" className="text-xs font-medium text-foreground">
          {t("studios.recipes.fileLabel")}
        </label>
        <input
          ref={fileInputRef}
          id="studio-recipe-import-file"
          type="file"
          accept="application/json,.json"
          data-testid="studio-recipe-file-input"
          disabled={importing || readOnly}
          onChange={(event) => {
            void handleFileChange(event);
          }}
          className="block w-full text-xs text-muted-foreground file:mr-3 file:rounded-[var(--r-md)] file:border file:border-border file:bg-[var(--s2)] file:px-3 file:py-1 file:text-xs file:font-medium file:text-foreground disabled:opacity-50"
        />
      </div>

      <div className="flex flex-col gap-1">
        <label htmlFor="studio-recipe-import-json" className="text-xs font-medium text-foreground">
          {t("studios.recipes.jsonLabel")}
        </label>
        <textarea
          id="studio-recipe-import-json"
          data-testid="studio-recipe-json-input"
          rows={6}
          disabled={importing || readOnly}
          value={rawJson}
          onChange={(event) => {
            setRawJson(event.target.value);
            setOverwriteConfirmed(false);
            setImportError(null);
            setImportedName(null);
          }}
          placeholder={t("studios.recipes.jsonPlaceholder")}
          className="rounded-[var(--r-md)] border border-border bg-[var(--sunk)] p-2.5 font-mono text-xs outline-none focus-visible:border-ring"
        />
      </div>

      {parsedState.parseError && (
        <p
          role="alert"
          data-testid="studio-recipe-parse-error"
          className="rounded-[var(--r-md)] border border-status-failed/40 bg-status-failed/10 px-3 py-2 text-xs text-status-failed"
        >
          {parsedState.parseError}
        </p>
      )}

      {parsedState.recipe && (
        <div
          data-testid="studio-recipe-preview"
          className="flex flex-col gap-2 rounded-[var(--r-md)] border border-border bg-card p-3 text-xs"
        >
          <p className="font-semibold text-foreground">{t("studios.recipes.previewTitle")}</p>
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-medium text-foreground">{parsedState.recipe.name}</span>
            {parsedState.recipe.recipeId && (
              <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                {parsedState.recipe.recipeId}
              </span>
            )}
            <span className="rounded-full bg-[var(--s2)] px-2 py-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
              {parsedState.recipe.category}
            </span>
          </div>
          <p className="text-muted-foreground">{parsedState.recipe.description}</p>
          <p className="text-[length:var(--t-2xs)] text-muted-foreground">
            {parsedState.recipe.targetPlatforms.join(", ")} ·{" "}
            {parsedState.recipe.locales.join(", ")}
          </p>
          <p className="text-[length:var(--t-2xs)] text-foreground">
            {parsedState.recipe.pipelineStages.join(" → ")}
          </p>
        </div>
      )}

      {conflictingRecipe && (
        <div
          data-testid="studio-recipe-conflict-banner"
          className="flex flex-col gap-2 rounded-[var(--r-md)] border border-status-waiting/50 bg-status-waiting/10 p-3 text-xs"
        >
          <div className="flex items-start gap-2">
            <AlertTriangle className="mt-0.5 size-4 shrink-0 text-status-waiting" />
            <p className="text-foreground">
              {conflictingRecipe.isBuiltIn
                ? t("studios.recipes.conflictBuiltIn")
                : t("studios.recipes.conflictExisting")}
            </p>
          </div>
          <label className="flex items-center gap-2 text-xs font-medium text-foreground">
            <input
              type="checkbox"
              data-testid="studio-recipe-overwrite-checkbox"
              checked={overwriteConfirmed}
              disabled={importing}
              onChange={(event) => setOverwriteConfirmed(event.target.checked)}
            />
            <span>{t("studios.recipes.overwrite")}</span>
          </label>
        </div>
      )}

      {importError && (
        <p
          role="alert"
          data-testid="studio-recipe-import-error"
          className="rounded-[var(--r-md)] border border-status-failed/40 bg-status-failed/10 px-3 py-2 text-xs text-status-failed"
        >
          {importError}
        </p>
      )}

      {importedName && (
        <div
          data-testid="studio-recipe-import-success"
          className="flex items-center gap-1.5 rounded-[var(--r-md)] border border-status-done/40 bg-status-done/10 px-3 py-2 text-xs text-status-done"
        >
          <CheckCircle2 className="size-4" />
          <span>{t("studios.recipes.importSuccess", { name: importedName })}</span>
        </div>
      )}

      <div className="flex justify-end">
        <Button
          type="button"
          size="sm"
          data-testid="studio-recipe-import-submit"
          disabled={!canSubmit}
          onClick={() => {
            void handleImport();
          }}
        >
          <Upload className="size-3.5" />
          {importing ? t("studios.recipes.importing") : t("studios.recipes.confirmImport")}
        </Button>
      </div>
    </div>
  );
}

export function StudioRecipeImportDialog({
  open,
  onOpenChange,
  studiosApi,
  existingRecipes,
  readOnly = false,
  onImported,
}: StudioRecipeImportDialogProps) {
  const { t } = useI18n();
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent data-testid="studio-recipe-import-dialog" className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{t("studios.recipes.importTitle")}</DialogTitle>
          <DialogDescription>{t("studios.recipes.importDescription")}</DialogDescription>
        </DialogHeader>
        {open ? (
          <StudioRecipeImportDialogBody
            studiosApi={studiosApi}
            existingRecipes={existingRecipes}
            readOnly={readOnly}
            onImported={onImported}
          />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

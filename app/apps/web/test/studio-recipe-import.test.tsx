import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { StudioBotRecipeCard } from "@/components/studios/studio-hub";
import { StudioRecipeImportDialog } from "@/components/studios/studio-recipe-import-dialog";

const EXISTING_RECIPES: readonly StudioBotRecipeCard[] = [
  {
    id: "youtube-shorts-factory",
    name: "YouTube Shorts Factory",
    category: "shorts",
    description: "Built-in shorts pipeline",
    targetPlatforms: ["youtube_shorts"],
    locales: ["ko"],
    pipelineStages: ["Scout", "Script"],
    artifactFilenames: ["기준표.md"],
    qaChecks: [],
    isBuiltIn: true,
  },
];

describe("StudioRecipeImportDialog", () => {
  it("unwraps exported recipe bundles, rejects invalid JSON, and refreshes list on import", async () => {
    const onImported = vi.fn();
    const importStudioRecipe = vi.fn().mockResolvedValue({
      recipe: {
        recipeId: "custom-newsletter",
        name: "Weekly Newsletter",
        category: "newsletter",
        description: "Weekly editorial digest",
        targetPlatforms: ["web"],
        locales: ["ko", "en"],
        pipelineStages: ["Collect", "Draft", "Review"],
      },
    });

    render(
      <StudioRecipeImportDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ importStudioRecipe }}
        existingRecipes={EXISTING_RECIPES}
        onImported={onImported}
      />,
    );

    const textarea = screen.getByTestId("studio-recipe-json-input");
    fireEvent.change(textarea, { target: { value: "{invalid json" } });
    expect(screen.getByTestId("studio-recipe-parse-error")).toBeTruthy();
    expect((screen.getByTestId("studio-recipe-import-submit") as HTMLButtonElement).disabled).toBe(
      true,
    );

    const exportBundle = {
      bundle: {
        version: 1,
        exportedAt: "2026-12-21T12:00:00.000Z",
        recipe: {
          recipeId: "custom-newsletter",
          name: "Weekly Newsletter",
          category: "newsletter",
          description: "Weekly editorial digest",
          targetPlatforms: ["web"],
          locales: ["ko", "en"],
          pipelineStages: ["Collect", "Draft", "Review"],
        },
      },
    };
    fireEvent.change(textarea, { target: { value: JSON.stringify(exportBundle) } });
    expect(screen.getByTestId("studio-recipe-preview")).toBeTruthy();
    expect(screen.queryByTestId("studio-recipe-conflict-banner")).toBeNull();

    fireEvent.click(screen.getByTestId("studio-recipe-import-submit"));
    await waitFor(() => {
      expect(screen.getByTestId("studio-recipe-import-success")).toBeTruthy();
    });
    expect(importStudioRecipe).toHaveBeenCalledTimes(1);
    expect(onImported).toHaveBeenCalledTimes(1);
    expect((screen.getByTestId("studio-recipe-import-submit") as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("requires explicit overwrite confirmation when recipeId conflicts with an existing recipe", async () => {
    const importStudioRecipe = vi.fn().mockResolvedValue({
      recipe: {
        recipeId: "youtube-shorts-factory",
        name: "Custom Shorts Override",
        category: "youtube",
        description: "Override description",
        targetPlatforms: ["youtube_shorts"],
        locales: ["ko"],
        pipelineStages: ["Scout", "Render"],
      },
    });

    render(
      <StudioRecipeImportDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ importStudioRecipe }}
        existingRecipes={EXISTING_RECIPES}
      />,
    );

    const conflicting = {
      recipeId: "youtube-shorts-factory",
      name: "Custom Shorts Override",
      category: "youtube",
      description: "Override description",
      targetPlatforms: ["youtube_shorts"],
      locales: ["ko"],
      pipelineStages: ["Scout", "Render"],
    };
    fireEvent.change(screen.getByTestId("studio-recipe-json-input"), {
      target: { value: JSON.stringify(conflicting) },
    });

    expect(screen.getByTestId("studio-recipe-conflict-banner")).toBeTruthy();
    const submit = screen.getByTestId("studio-recipe-import-submit") as HTMLButtonElement;
    expect(submit.disabled).toBe(true);

    fireEvent.click(screen.getByTestId("studio-recipe-overwrite-checkbox"));
    expect(submit.disabled).toBe(false);

    fireEvent.click(submit);
    await waitFor(() => {
      expect(importStudioRecipe).toHaveBeenCalledTimes(1);
    });
  });
});

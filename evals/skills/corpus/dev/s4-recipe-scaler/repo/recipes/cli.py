"""`python -m recipes.cli FILE SERVINGS`."""

from __future__ import annotations

import sys

from recipes.errors import RecipeError
from recipes.recipe import parse_recipe
from recipes.scale import for_servings


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        sys.stderr.write("usage: recipes FILE SERVINGS\n")
        return 2
    try:
        with open(argv[0], encoding="utf-8") as handle:
            recipe = parse_recipe(handle.read())
        servings = int(argv[1])
        sys.stdout.write(for_servings(recipe, servings).render() + "\n")
    except (OSError, ValueError, RecipeError) as exc:
        sys.stderr.write(f"recipes: {exc}\n")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

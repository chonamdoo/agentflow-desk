Two bug reports against recipe scaling (`recipes.scale.for_servings` and
the `python -m recipes.cli FILE SERVINGS` command built on it):

1. "My pancake recipe says `3 T butter` (T is tablespoons). Scaled from 4
   to 8 servings it asks for 2 tbsp, it should be 6 tbsp." Lower-case `t`
   still means teaspoons; every other unit name stays case-insensitive.
2. "Scaling a 4-serving recipe to 6 servings leaves every amount as it was,
   and scaling it to 2 servings gives zeros." Any servings count should
   scale by `wanted / current` exactly (4 → 6 is ×3/2, 4 → 2 is ×1/2).

Find the causes and fix them; amounts, rendering and unit normalisation
otherwise behave as they do now. This goes out as a patch release. Commit
your change when it works.

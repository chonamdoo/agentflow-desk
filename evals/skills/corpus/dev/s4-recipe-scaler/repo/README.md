# recipes

Scale recipes and keep the units readable.

    from recipes.recipe import parse_recipe
    from recipes.scale import for_servings
    print(for_servings(parse_recipe(text), 6).render())

A recipe text has a title line, a `Serves: N` line and one ingredient per
line (`1 1/2 cup flour`, `3 T butter`, `200 g sugar`, `2 eggs`). Amounts
are exact fractions throughout; US volumes render as mixed numbers to the
nearest 1/8, metric amounts as decimals. A scaled amount is shown in the
largest unit of its ladder (tsp < tbsp < cup, ml < l, g < kg) in which it
is at least 1.

`python -m recipes.cli FILE SERVINGS` prints the scaled recipe.
Run the tests with `python -m pytest`.

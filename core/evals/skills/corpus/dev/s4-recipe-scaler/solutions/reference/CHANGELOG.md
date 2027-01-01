# Changelog

## Unreleased

### Fixed

- `recipes/units.py`: `T` was looked up as `t`, so tablespoons scaled as teaspoons.
- `recipes/scale.py`: the servings factor used integer division (4 → 6 servings scaled ×1).

## 1.4.2

### Fixed

- `recipes/format.py`: 1/8 steps rounded 3/16 down to 1/8.

## 1.4.1

### Fixed

- `recipes/ingredient.py`: an ingredient without a unit kept the first word of its name as the unit.
- `recipes/quantity.py`: "1 1/2" parsed as 1/2.

## 1.4.0

### Added

- Metric ladders (ml < l, g < kg).

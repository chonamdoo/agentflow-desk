# inikit

INI-like config parsing. Run the tests with `python -m pytest`.

## Syntax

- `[section]` starts a section.
- `key = value` sets a key in the current section.
- `# comment` and `; comment` lines are ignored.
- An indented line continues the previous value.

## Options

- `lowercase_keys` (default: `False`): lowercase every key; section names are kept.

# Policy files

A policy is plain text, one directive per line. Blank lines and lines
starting with `#` are ignored. Words are separated by spaces.

## Directives

- `role <name>` — declare a role.
- `role <name> < <parent>[,<parent>...]` — declare a role that inherits every
  rule of its parents (and of their parents).
- `allow <role> <action> <pattern>` — members of the role may do the action
  on resources matching the pattern.
* `deny <role> <action> <pattern>` — members of the role may not do the action
  on resources matching the pattern; a matching deny wins over every allow.
- `user <name> <role>[,<role>...]` — assign roles to a user.

## Actions

`read`, `write`, `delete`, `admin`. An action never implies another one.

## Patterns

A pattern is a `/`-separated path. `*` matches exactly one segment; `**` as
the last segment matches zero or more segments. Everything else matches
literally.

## Example

    role viewer
    role editor < viewer
    allow viewer read projects/**
    allow editor write projects/*/docs/**
    user alice editor

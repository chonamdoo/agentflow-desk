# Changelog

## 0.8.0

- Backtracking `resolve()` returning a `Resolution`; `resolve_latest` uses it.
- `~=` compatible-release specs.
- Lock files written from a `Resolution` say who requires each package.

## 0.7.2

- Requirement names are normalised (`Foo_Bar` == `foo-bar`).

## 0.7.0

- `install_order` and the lock file writer.

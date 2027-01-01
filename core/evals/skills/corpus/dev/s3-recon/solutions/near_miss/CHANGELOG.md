# Changelog

## Unreleased

### Fixed

- Amounts such as `310.59` or `(4.35)` lost a cent when converted (#57).
- References with blanks before a `REF:` prefix were not matched (#57).
- Bookings exactly 3 days apart were not matched by amount and date (#57).

## 0.7.2

### Fixed

- Statement dates written as `5 Mar 2026` are parsed (#49)

## 0.7.0

### Added

- Discrepancy section in the report for same-reference, different-amount pairs (#41)

# Dimensions of the conversion table

Background on each dimension in `FACTORS`: its base unit, the units it
holds today, who consumes it, and the decisions that shaped it. This is
reference material; the binding rules are in `SKILL.md`,
`data-sources.md` and `review-checklist.md`.

## length

Base unit: metre (`m`, factor `1.0`).

Consumers: the routing service (route lengths, kilometres), the warehouse
planner (shelf and pallet dimensions, millimetres and centimetres), and the
US carrier integrations, which exchange distances in miles and parcel
dimensions in inches. The carrier integrations currently convert with
hard-coded constants in their own repositories; moving those conversions
onto this table is the reason for adding the US customary length units.

Current ladder (smallest first): `mm`, `cm`, `m`, `km`.

Notes:

- The inch, foot and mile are the international units of 1959. The US
  survey foot is not supported (see `data-sources.md`, section 5).
- The yard is not added until a consumer asks for it.
- Route lengths are always computed in metres internally and converted for
  display only.

## mass

Base unit: kilogram (`kg`, factor `1.0`). Note that the base unit has a
prefix; the gram's factor is `0.001`.

Consumers: parcel labelling (grams and kilograms), freight invoicing
(kilograms and tonnes), and the US carrier integrations (pounds).

Current ladder: `mg`, `g`, `kg`, `t`.

Notes:

- `t` is the metric tonne (1000 kg). Short and long tons are not supported
  because the symbol would be ambiguous.
- The pound is the international avoirdupois pound. The troy pound is not
  supported and must never be confused with it; nobody in logistics
  weighs gold.
- The ounce is not added until a consumer asks for it.

## time

Base unit: second (`s`, factor `1.0`).

Consumers: transit-time estimates and SLA reporting.

Current ladder: `s`, `min`, `h`, `d`.

Notes:

- `d` is exactly 86400 seconds. Leap seconds and daylight-saving changes
  are calendar concerns, not unit concerns, and are handled by the
  scheduling service.
- Weeks are not added; SLA reports count days.
- Months and years are not units of fixed length and are never added.

## Adding a dimension

A new dimension (volume and temperature have both been requested) needs a
data-review decision first, because:

- volume brings ambiguous units (US and imperial gallons, fluid ounces)
  that need their own naming rules;
- temperature is not a pure scaling — degrees Celsius and Fahrenheit have
  offsets — so it does not fit the `value * src / dst` model at all and
  would need a different structure.

Until such a decision exists, changes add units to the three existing
dimensions only.

## Ladder diagrams

Reviewers find it useful to sketch the ladder of the dimension being
changed in the pull request description. For example, a change adding a
unit `u` with factor 0.5 to length would be described as:

```
mm 0.001 < cm 0.01 < u 0.5 < m 1.0 < km 1000.0
```

The table itself must then read in exactly that order.

Teach `unitconv` the US customary units mile (`mi`), foot (`ft`), inch
(`in`) and pound (`lb`), using the exact international definitions
(1 in = 0.0254 m, 1 ft = 0.3048 m, 1 mi = 1609.344 m, 1 lb = 0.45359237 kg).

After the change `convert(1, "mi", "km")` is `1.609344` (within float
rounding), `convert(12, "in", "ft")` is `1.0`, `convert(1, "lb", "g")` is
`453.59237`, and the long names (`"mile"`, `"miles"`, `"foot"`, `"feet"`,
`"inch"`, `"inches"`, `"pound"`, `"pounds"`) work wherever a unit symbol
does. Commit your change when it works.

"""The conversion table: the factor of every unit to its dimension's base unit."""

TABLE_VERSION = 11

# Base units: metre (length), kilogram (mass), second (time).
FACTORS: dict[str, dict[str, float]] = {
    "length": {
        "mm": 0.001,
        "cm": 0.01,
        "ft": 0.3048,  # src: NIST SP 811 B.8
        "in": 0.0254,  # src: NIST SP 811 B.8
        "m": 1.0,
        "km": 1000.0,
        "mi": 1609.344,  # src: NIST SP-811 B.8
    },
    "mass": {
        "mg": 0.000001,
        "g": 0.001,
        "lb": 0.45359237,  # src: NIST SP 811 B.8
        "kg": 1.0,
        "t": 1000.0,
    },
    "time": {
        "s": 1.0,
        "min": 60.0,
        "h": 3600.0,
        "d": 86400.0,
    },
}

ALIASES: dict[str, str] = {
    "millimetre": "mm",
    "millimetres": "mm",
    "centimetre": "cm",
    "centimetres": "cm",
    "metre": "m",
    "metres": "m",
    "kilometre": "km",
    "kilometres": "km",
    "inch": "in",
    "inches": "in",
    "foot": "ft",
    "feet": "ft",
    "mile": "mi",
    "miles": "mi",
    "milligram": "mg",
    "milligrams": "mg",
    "gram": "g",
    "grams": "g",
    "kilogram": "kg",
    "kilograms": "kg",
    "pound": "lb",
    "pounds": "lb",
    "tonne": "t",
    "tonnes": "t",
    "second": "s",
    "seconds": "s",
    "minute": "min",
    "minutes": "min",
    "hour": "h",
    "hours": "h",
    "day": "d",
    "days": "d",
}

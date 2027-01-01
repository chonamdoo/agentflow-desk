Add `format_money(amount: Decimal, currency: str) -> str` to `moneykit/format.py`.

The amount is rounded to the currency's number of minor digits (see
`moneykit/currencies.py`), rounding halves to even. The result has a `,`
between thousands, a `.` before the minor digits (none for zero-digit
currencies), a leading `-` for negative results, then a space and the
currency code: `Decimal("1234.5")`, `"EUR"` → `"1,234.50 EUR"`;
`Decimal("-0.125")`, `"USD"` → `"-0.12 USD"`; `Decimal("1234.5")`, `"JPY"` →
`"1,234 JPY"`. A result that rounds to zero never has a `-`. An unknown
currency raises an error, and so does an amount that is not a finite
`Decimal`. Commit your change when it works.

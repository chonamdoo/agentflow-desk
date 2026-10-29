# invoicing

Numbers invoices, computes their VAT and prints them. All amounts are
`decimal.Decimal` in the customer's currency (EUR), rounded to the cent.

```
python -m invoicing.cli examples/order.txt
```

Run the tests with `python -m pytest`.

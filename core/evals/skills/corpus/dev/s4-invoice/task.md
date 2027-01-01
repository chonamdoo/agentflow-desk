Extend `invoicing` with VAT per tax class, reverse charge, Austria and
credit notes.

1. **VAT per tax class.** `build_invoice` currently taxes the whole net at
   the standard rate. Group the lines by `tax_class` instead: the
   invoice's `breakdown` has one `TaxLine` per class that occurs, sorted by
   class name, whose `net` is the sum of that class's line nets and whose
   `tax` is `net × rate(region, class)` rounded to the cent, halves away
   from zero. The invoice's `tax` is the sum of the breakdown taxes and
   `total` is `net + tax`.
2. **Austria.** Region `AT`: standard 20 %, reduced 10 %, zero 0 %.
3. **Reverse charge.** For a customer with `reverse_charge=True` every
   breakdown row has rate `0` and tax `0.00`, and the invoice's `notes`
   contain `Reverse charge: VAT to be accounted for by the recipient (VAT ID <vat_id>)`.
   Such a customer without a `vat_id` raises a `ValueError`.
4. **Number series.** Replace `numbering.next_invoice_number(last, year)`
   by `numbering.next_number(series, last, year)` for the series `"INV"`
   (invoices) and `"CN"` (credit notes), with the same format and rules
   per series (each series has its own gap-free sequence that restarts
   every year). An unknown series, or a `last` number from another series,
   raises a `ValueError`. `InvoiceStore.last_number(series="INV")` returns
   the last issued number of that series. Move every caller in the package
   to `next_number`.
5. **Credit notes.** `invoice.build_credit_note(invoice, store, issue_date, lines=None) -> Invoice`
   issues a credit note (an `Invoice` numbered in the `"CN"` series, with
   `references` set to the invoice's number, for the same customer) that
   credits `lines` of the invoice (all of them when `None`): each credited
   line is the original with its quantity negated, and VAT, reverse charge,
   breakdown and totals are computed exactly as for an invoice, so the
   amounts are negative. A line that is not on the invoice, or a credit
   that would make the credit notes of an invoice exceed its total, raises
   a `ValueError`.

Commit your change when it works.

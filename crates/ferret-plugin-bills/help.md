# Electronic Invoices

An electronic invoice is a file for computers. Here you read it as an invoice, with its digital signature checked offline.

## What you see

Select the file: who sends it, who gets it, Peppol routing IDs and order references, each line, the taxes, what there is to pay, and whether its digital signature is intact.

For an invoice inside a PDF (Factur-X / ZUGFeRD), right-click it and choose **Electronic Invoices…**

## Many invoices and tax summary

1. Select all the invoice files (`.xml`, `.xsig`, `.pdf`).
2. Right-click them and choose **Electronic Invoices…** to see the **Tax & invoice summary** grouped by currency (net base, taxes, withholdings, net total subtracting credit notes, and signed count).
3. Press **Save as an Excel Table** to export a workbook with three sheets: **Invoices**, **Lines** and **Summary**.

## Which ones it knows

| Region | Format |
|---|---|
| Spain | Facturae (`.xml`, `.xsig`, XAdES) |
| Europe | Peppol BIS Billing 3.0, XRechnung, UBL 2.1, CII |
| France, Germany | Factur-X and ZUGFeRD, inside a PDF |
| Italy | FatturaPA (`.xml`) |
| Poland | KSeF |
| Mexico | CFDI 3.3 / 4.0 (seal and SAT stamp) |
| Colombia, Peru and others with UBL | UBL 2.1 (including `AttachedDocument`) |

## Digital signatures

- **XMLDSig and XAdES** signatures (RSA and ECDSA) and document digests are verified offline against the embedded X.509 certificate: if a single amount or character was changed after signing, Ferret warns you immediately.
- A good signature says that nothing changed since it was signed, not who signed it: anybody can make a certificate with any name. Ferret does not check that the certificate is trusted or revoked, nor the state of the invoice at the tax office, because the plugin has no network access.
- **Signed, not checked** means that the signature is of a kind this plugin does not know, or that it does not cover the whole invoice.
- Of a Mexican **CFDI** 3.3 or 4.0 the seal of who sends it is checked, also with the complements of the SAT. Of an older one, or with a complement of others, only that its seal, its stamp and its certificate belong together.
- Any other XML that is not an invoice is handed to the next XML previewer.

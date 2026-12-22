# Electronic Invoices

An electronic invoice is a file for computers. Here you read it as an invoice.

## What you see

Select the file: who sends it, who gets it, each line, the taxes and what there is to pay.

For an invoice inside a PDF, right-click it and choose **Electronic Invoices…**

## Many invoices in a table

1. Select all the files.
2. Right-click them and choose **Electronic Invoices…**
3. Press **Save as an Excel Table**.

It has a sheet with a row for each invoice, and another with all their lines. Excel, LibreOffice and Google Sheets open it.

## Which ones it knows

| Country | Format |
|---|---|
| Spain | Facturae (`.xml`, `.xsig`) |
| Europe | UBL and CII: Peppol, XRechnung |
| France, Germany | Factur-X and ZUGFeRD, inside a PDF |
| Italy | FatturaPA (`.xml`) |
| Poland | KSeF |
| Mexico | CFDI |
| Colombia, Peru and others with UBL | UBL 2.1 |

## Good to know

- **It does not check them.** It shows what the file says, not whether the signature is good or the tax office has it.
- Credit notes keep the sign they have in the file.
- Any other XML is shown as text.

# CSV & Tables

Shows files of data as a table, with all of their rows, and saves them as Excel.

## What you see

Every row and every column, also in files with millions of them.

- **Click the name of a column** to sort by it; click again for the other way round. Numbers are sorted as numbers.
- **Write in the search** to leave only the rows that have a text.
- **View › About its columns**: how many cells have a value, how many are different, from which to which they go, the mean and the most common one.

| File | How it is read |
|---|---|
| `.csv` | It finds the separator by itself: comma, semicolon, tab… |
| `.tsv` | Columns separated by tabs |
| `.jsonl` | One row per line, with the names of the fields as columns |

## Save it as something else

Right-click the file and choose **Save as Excel**, **Save as JSON** or **Save as CSV**. The new file is next to it, and yours does not change.

## Good to know

- Files that Excel saves, also with accents, are read well.
- Codes such as `007` or a long account number stay as they are when saved as Excel: they do not lose their zeros or their digits.
- If some rows have more or fewer cells than columns, it says how many.
- Excel takes 1,048,576 rows. A larger table is not saved as Excel, and it tells you.
- With a Ferret older than 0.33 only the first 200 rows are seen.

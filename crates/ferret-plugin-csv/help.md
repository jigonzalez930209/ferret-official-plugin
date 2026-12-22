# CSV & Tables

Shows files of data as a table, with their columns lined up.

## What you see

Up to **200 rows** and **24 columns**. Long cells are cut.

| File | How it is read |
|---|---|
| `.csv` | It finds the separator by itself: comma, semicolon, tab… |
| `.tsv` | Columns separated by tabs |
| `.jsonl` | One row per line, with the names of the fields as columns |

## Good to know

- Files that Excel saves, also with accents, are read well.
- It does not change the file. To edit it, open it with your spreadsheet.

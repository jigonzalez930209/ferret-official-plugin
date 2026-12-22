# Parquet

See what a Parquet file holds without writing code.

## What you see

- The **columns** and the type of each one.
- The first **50 rows**, with up to 24 columns.

## Good to know

- Only the start of the data is read, so big files open quickly.
- If the first block of rows is too large to read quickly, you see only the columns.

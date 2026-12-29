# Parquet, Arrow & Avro

See what a file of data holds without writing code.

## What you see

- The **rows**. Click the name of a column to sort by it, and write in the search to leave only the rows that have a text.
- **View › About its columns**: how many cells have a value, how many are different, from which to which they go, the mean and the most common one.
- In a Parquet file, also its **columns** with the type of each one, and how it was made.

| File | From |
|---|---|
| `.parquet` | Spark, pandas, DuckDB, BigQuery |
| `.arrow`, `.feather` | pandas, R, Polars |
| `.avro` | Kafka, Hadoop |

## Save it as something else

Right-click the file and choose **Save as Excel**, **Save as CSV** or **Save as JSON**. The new file is next to it, and yours does not change.

## Good to know

- Of a very large file only the first rows are read, 12 million cells, and it says so. Sorting and searching are among those.
- Excel takes 1,048,576 rows. A larger table is not saved as Excel, and it tells you.
- Files of the first version of Feather, from before 2020, cannot be read.
- With a Ferret older than 0.33 only the first 50 rows are seen.

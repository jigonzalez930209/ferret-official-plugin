# SQLite Databases

Look inside a database without writing queries, or writing them.

## What you see

All the rows of a table. **Table**, above, changes to another one; the views are there too.

- **Click the name of a column** to sort by it; click again for the other way round.
- **Write in the search** to leave only the rows that have a text.
- **View › About its columns**: how many cells have a value, how many are different, from which to which they go, the mean and the most common one.
- Below the rows, the tables it goes with and how it was made.

## Ask with SQL

Write a query in **Query**, above the table, or right-click the database and choose **Ask with SQL…** for a longer one. Its rows are sorted, searched and copied as those of a table.

```sql
SELECT country, count(*) FROM customers GROUP BY country
```

Only queries that read are run: they begin with `SELECT`, `WITH` or `VALUES`. One that takes too long is stopped.

## Save it

Right-click the database and choose:

- **Save as Excel**: one workbook, with a sheet for each table.
- **Save as CSV**: one file, or a folder with one for each table if there are several.

## Good to know

- **It never writes** in the database, not even next to it while you look, even while a program is using it.
- Not every `.db` is from SQLite. If it is something else, or it is encrypted, it says so.
- Pictures and other files kept in a cell are seen as their size.
- With a Ferret older than 0.33 only the first rows of each table are seen.

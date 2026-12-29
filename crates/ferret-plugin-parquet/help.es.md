# Parquet, Arrow y Avro

Mira qué guarda un archivo de datos sin escribir código.

## Qué ves

- Las **filas**. Haz clic en el nombre de una columna para ordenar por ella, y escribe en el buscador para dejar solo las filas que tienen un texto.
- **Vista › Sobre sus columnas**: cuántas celdas tienen valor, cuántos son distintos, desde cuál hasta cuál van, la media y el más repetido.
- En un Parquet, también sus **columnas** con el tipo de cada una, y cómo se hizo.

| Archivo | De |
|---|---|
| `.parquet` | Spark, pandas, DuckDB, BigQuery |
| `.arrow`, `.feather` | pandas, R, Polars |
| `.avro` | Kafka, Hadoop |

## Guardarlo como otra cosa

Haz clic derecho en el archivo y elige **Guardar como Excel**, **Guardar como CSV** o **Guardar como JSON**. El archivo nuevo queda al lado, y el tuyo no cambia.

## Conviene saber

- De un archivo muy grande solo se leen las primeras filas, 12 millones de celdas, y lo dice. Se ordena y se busca entre esas.
- Excel admite 1.048.576 filas. Una tabla mayor no se guarda como Excel, y te lo dice.
- Los archivos de la primera versión de Feather, de antes de 2020, no se pueden leer.
- Con un Ferret anterior al 0.33 solo se ven las primeras 50 filas.

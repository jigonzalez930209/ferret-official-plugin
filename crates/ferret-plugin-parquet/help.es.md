# Parquet

Mira qué guarda un archivo Parquet sin escribir código.

## Qué ves

- Las **columnas** y el tipo de cada una.
- Las primeras **50 filas**, con hasta 24 columnas.

## Conviene saber

- Solo se lee el principio de los datos, así que los archivos grandes se abren rápido.
- Si el primer bloque de filas es demasiado grande para leerlo rápido, ves solo las columnas.

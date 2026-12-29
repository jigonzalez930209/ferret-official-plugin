# Bases de datos SQLite

Mira dentro de una base de datos sin escribir consultas, o escribiéndolas.

## Qué ves

Todas las filas de una tabla. **Tabla**, arriba, cambia a otra; las vistas también están.

- **Haz clic en el nombre de una columna** para ordenar por ella; otro clic la pone al revés.
- **Escribe en el buscador** para dejar solo las filas que tienen un texto.
- **Vista › Sobre sus columnas**: cuántas celdas tienen valor, cuántos son distintos, desde cuál hasta cuál van, la media y el más repetido.
- Debajo de las filas, las tablas con las que va y cómo se creó.

## Consultar con SQL

Escribe una consulta en **Consulta**, encima de la tabla, o haz clic derecho en la base de datos y elige **Consultar con SQL…** para una más larga. Sus filas se ordenan, se buscan y se copian como las de una tabla.

```sql
SELECT pais, count(*) FROM clientes GROUP BY pais
```

Solo se ejecutan consultas que leen: empiezan por `SELECT`, `WITH` o `VALUES`. Una que tarda demasiado se detiene.

## Guardarla

Haz clic derecho en la base de datos y elige:

- **Guardar como Excel**: un libro, con una hoja por cada tabla.
- **Guardar como CSV**: un archivo, o una carpeta con uno por tabla si hay varias.

## Conviene saber

- **Nunca escribe** en la base de datos, ni a su lado mientras miras, aunque un programa la esté usando.
- No todos los `.db` son de SQLite. Si es otra cosa, o está cifrada, lo dice.
- Las imágenes y otros archivos guardados en una celda se ven como su tamaño.
- Con un Ferret anterior al 0.33 solo se ven las primeras filas de cada tabla.

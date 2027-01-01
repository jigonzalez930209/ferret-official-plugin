# Imágenes de microscopio

Mira las imágenes de un microscopio sin abrir su programa.

## Qué ves

- **Microscopios de fuerza atómica** de Bruker, Veeco y Digital Instruments: archivos numerados (`.000` a `.999`) y `.spm`. La altura, la fase y los demás canales, con sus unidades, el tamaño del barrido y la rugosidad.
- **Confocal y fluorescencia**: OME-TIFF, ImageJ y los `.lsm` y `.czi` de Zeiss. Los canales juntos con sus colores y cada uno por separado, las alturas y los momentos.
- **Astronomía**: `.fits` y `.fts`. Sus imágenes, con lo tenue aclarado, el objeto, el telescopio, el filtro y la fecha, y las columnas de sus tablas.
- **Cualquier otro `.tif`**: de 16 y 32 bits, con números reales y con muchas imágenes.

## Conviene saber

- Las imágenes oscuras se aclaran para que se vean. Una foto de 8 bits conserva sus colores.
- En una imagen de altura se quitan la inclinación de la muestra y los saltos entre líneas. La escala es la que se eligió en el microscopio; si deja fuera gran parte de la muestra, se usa una más amplia.
- La rugosidad es la de toda la imagen mostrada, con sus partículas.
- De un archivo con muchas imágenes se muestran 24, repartidas por todo el archivo.
- Las curvas de fuerza y los archivos de otros fabricantes (`.lif`, `.nd2`) todavía no se pueden mostrar. De un `.czi` se leen las imágenes sin comprimir, con zstd y en JPEG XR. Las imágenes FITS comprimidas todavía no se pueden mostrar. Si tiene varias escenas se muestra cada una, con los detalles de la primera.
- Tus archivos solo se leen, nunca se cambian.

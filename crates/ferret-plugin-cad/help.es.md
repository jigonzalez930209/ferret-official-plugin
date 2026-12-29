# Planos CAD

Muestra planos DXF y DWG en la vista previa, sin AutoCAD.

## Qué ves

Primero el **dibujo** y después cada una de sus **láminas**, como se imprimirían. Para verlos de cerca, pulsa <kbd>Shift</kbd>+<kbd>Espacio</kbd>, y usa <kbd>Ctrl</kbd> y la rueda para acercarte.

- Con un tema oscuro, el dibujo tiene el fondo oscuro, como en los programas de CAD. Las láminas son siempre blancas.
- Sobre blanco, los colores más pálidos se dibujan más oscuros, para que se lean.
- Los textos del plano se pueden buscar con el buscador de la vista previa.
- **Capas**, encima del plano, enciende o apaga cada una. Solo cambia lo que ves.
- **Para medir**, ábrelo a ventana completa y usa la regla: da la distancia en las unidades del plano. Con tres puntos o más, da también el **área** que encierran. Si el plano no dice cuáles son, pone `u`. En los planos con varias láminas no hay regla, porque cada una tiene su escala.

## Guardarlo como otra cosa

Haz clic derecho en el plano y elige:

- **Guardar como PDF**: el dibujo y cada lámina en una página, con líneas nítidas y con sus capas.
- **Guardar el dibujo como SVG**: para usarlo en un documento o en la web.
- **Guardar como DXF**, para un DWG: para abrirlo en programas que no leen DWG.

El archivo nuevo queda al lado, y el plano no cambia. Las capas apagadas en el plano no se guardan.

## Conviene saber

- Dibuja líneas, curvas, textos, cotas, sombreados, bloques y tablas. Los modelos 3D sólidos se ven como sus líneas, o no se ven.
- Si el plano pide un tipo de letra que no tienes, se usa uno parecido.
- Lo que el plano toma de otros archivos no se busca.
- Nunca cambia el plano.
- Usa el motor de [CADCraft](https://github.com/storytold/cadcraft).

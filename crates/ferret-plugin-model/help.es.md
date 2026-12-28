# Modelos 3D

Mira un modelo antes de imprimirlo o de abrirlo en otro programa.

## Qué ves

El modelo, con sus colores y texturas si los tiene, sobre un suelo cuadriculado:

- **Arrastra** para girarlo hacia donde quieras. Se para en cuanto lo coges.
- La **rueda** lo acerca y lo aleja, y el **botón derecho** lo mueve.
- Los botones ocultan el suelo, vuelven a la primera vista y hacen que gire solo.

Hace falta Ferret 0.29; con uno anterior, el modelo solo gira. Debajo:

| Línea | Qué significa |
|---|---|
| **Tamaño** | Ancho, fondo y alto |
| **Volumen** | El plástico de una pieza maciza |
| **Peso** | Si fuera maciza. Una impresa pesa menos, porque va hueca |
| **Superficie cerrada** | Una impresora 3D la necesita cerrada. Si hay bordes abiertos, repárala antes |
| **Tiempo de impresión**, **Filamento** | Solo en un 3MF ya preparado con Bambu Studio u OrcaSlicer |

## Encima

- **Corte** enseña la mitad, para ver cómo es por dentro. El tamaño y el volumen siguen siendo los del modelo entero.
- **Material** cambia de qué está hecho para calcular el peso: plásticos, metales o madera.

Hace falta Ferret 0.32.

## Guardarlo como otra cosa

Haz clic derecho y elige **Guardar como STL**, para el programa de la impresora 3D, o **Guardar como GLB**, para la web, PowerPoint y Blender: este conserva los colores y las texturas. El archivo nuevo queda al lado, y el tuyo no cambia.

## Sus piezas

En la ventana completa, un STEP, 3MF, OBJ o glTF con varias piezas las muestra por su nombre, como en el
programa con el que se hizo. Oculta una para ver lo que hay detrás, o déjala sola. Hace falta Ferret 0.34.

## Formatos

`.stl`, `.step`, `.stp`, `.3mf`, `.obj`, `.glb`, `.gltf` y `.ply`.

## Conviene saber

- Las curvas de un STEP se convierten en triángulos pequeños. Si alguna cara no se puede leer, dice cuántas.
- Un STL no dice su unidad: se lee en milímetros, como hacen los programas de impresión.
- Con más de 600.000 triángulos se muestra un modelo simplificado, para girarlo con fluidez. El
  tamaño, el volumen y lo demás son los del modelo entero.
- No se pueden mostrar los modelos comprimidos con Draco o Meshopt, ni las nubes de puntos.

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
| **Superficie cerrada** | Una impresora 3D la necesita cerrada. Si hay bordes abiertos, repárala antes |
| **Tiempo de impresión**, **Filamento** | Solo en un 3MF ya preparado con Bambu Studio u OrcaSlicer |

## Sus piezas

En la ventana completa, un 3MF, OBJ o glTF con varias piezas las muestra por su nombre, como en el
programa con el que se hizo. Oculta una para ver lo que hay detrás, o déjala sola. Hace falta Ferret 0.34.

## Formatos

`.stl`, `.3mf`, `.obj`, `.glb`, `.gltf` y `.ply`.

## Conviene saber

- Un STL no dice su unidad: se lee en milímetros, como hacen los programas de impresión.
- Con más de 600.000 triángulos se muestra un modelo simplificado, para girarlo con fluidez. El
  tamaño, el volumen y lo demás son los del modelo entero.
- No se pueden mostrar los modelos comprimidos con Draco o Meshopt, ni las nubes de puntos.

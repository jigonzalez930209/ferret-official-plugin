# 3D Models

See a model before you print it or open it in another program.

## What you see

The model, with its colors and textures when it has them, on a floor with a grid:

- **Drag** to turn it any way. It stops as soon as you take it.
- The **wheel** brings it nearer or farther, and the **right button** moves it.
- The buttons hide the floor, go back to the first view, and make it turn by itself.

It needs Ferret 0.29; with an older one, the model only turns by itself. Below it:

| Line | What it means |
|---|---|
| **Size** | Width, depth and height |
| **Volume** | The plastic of a solid piece |
| **Closed surface** | A 3D printer needs it closed. With open edges, repair it first |
| **Printing time**, **Filament** | Only in a 3MF already sliced with Bambu Studio or OrcaSlicer |

## Its parts

In the whole window, a 3MF, OBJ or glTF with several parts lists them by name, as in the program
it was made with. Hide one to see what is behind it, or leave it alone. It needs Ferret 0.34.

## Formats

`.stl`, `.3mf`, `.obj`, `.glb`, `.gltf` and `.ply`.

## Good to know

- An STL does not say its unit: it is read as millimetres, as slicers do.
- With more than 600,000 triangles, a simplified model is shown, to turn it smoothly. Its size,
  volume and the rest are those of the whole one.
- Models packed with Draco or Meshopt, and clouds of points, cannot be shown.

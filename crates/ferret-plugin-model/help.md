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
| **Weight** | If it were solid. A printed one is lighter, for it is hollow |
| **Closed surface** | A 3D printer needs it closed. With open edges, repair it first |
| **Printing time**, **Filament** | Only in a 3MF already sliced with Bambu Studio or OrcaSlicer |

## Above it

- **Cut** shows half of it, to see how it is inside. The size and the volume are still those of the whole one.
- **Made of** changes the material the weight is worked out with: plastics, metals or wood.

They need Ferret 0.32.

## Save it as something else

Right-click it and choose **Save as STL**, for the slicer of a 3D printer, or **Save as GLB**, for the web, PowerPoint and Blender: this one keeps the colors and the textures. The new file is next to it, and yours does not change.

## Its parts

In the whole window, a STEP, 3MF, OBJ or glTF with several parts lists them by name, as in the program
it was made with. Hide one to see what is behind it, or leave it alone. It needs Ferret 0.34.

## Formats

`.stl`, `.step`, `.stp`, `.3mf`, `.obj`, `.glb`, `.gltf` and `.ply`.

## Good to know

- The curves of a STEP are turned into small triangles. If some face cannot be read, it says how many.
- An STL does not say its unit: it is read as millimetres, as slicers do.
- With more than 600,000 triangles, a simplified model is shown, to turn it smoothly. Its size,
  volume and the rest are those of the whole one.
- Models packed with Draco or Meshopt, and clouds of points, cannot be shown.

# CAD Plans

Shows DXF and DWG plans in the previewer, without AutoCAD.

## What you see

The **drawing** first and then each of its **sheets**, as they would be printed. To see them closer, press <kbd>Shift</kbd>+<kbd>Space</kbd>, and use <kbd>Ctrl</kbd> and the wheel to come nearer.

- In a dark theme the drawing has a dark background, as in CAD programs. The sheets are always white.
- Over white, the palest colors are drawn darker, so that they can be read.
- The texts of the plan can be found with the search of the previewer.
- **Layers**, above the plan, turns each one on or off. It only changes what you see.
- **To measure**, open it at full window and use the ruler: it gives the distance in the units of the plan. With three points or more, it also gives the **area** they enclose. A plan that does not say its units gives them as `u`. In plans with several sheets there is no ruler, because each sheet has its own scale.

## Save it as something else

Right-click the plan and choose:

- **Save as PDF**: the drawing and each sheet in a page, with sharp lines and with its layers.
- **Save the Drawing as SVG**: to use it in a document or on the web.
- **Save as DXF**, for a DWG: to open it in programs that do not read DWG.

The new file is next to it, and the plan does not change. Layers that are off in the plan are left out.

## Good to know

- It draws lines, curves, texts, dimensions, hatches, blocks and tables. Solid 3D models are seen as their lines, or not at all.
- A letter that the plan asks for and you do not have is drawn with a similar one.
- What the plan takes from other files is not looked for.
- It never changes the plan itself.
- It uses the engine of [CADCraft](https://github.com/storytold/cadcraft).

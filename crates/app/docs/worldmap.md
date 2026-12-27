# The map, models and collision

You can move things around in the world, reshape the ground and put your own models into the game. Open the views here with **View** in the menu.

> warn: These files change the world itself. Try your mod on a save you don't need.

## Place objects

1. Open **View**, **Map** and pick a part of the world on the left. A double-click on the map loads the part under the mouse.
2. Click an object to select it, drag it to move it. Hold **Shift** while dragging to move it up and down. The right mouse button moves the view.
3. For a new object, type its actor name on the right, for example `Enemy_Bokoblin_Junior`, and click **Add**.
4. **New link …** connects two objects, for example a switch and a door.

The names are in the {{link actorlist}}. If the game runs with the debugger, you see Link on the map and **Send Link here** teleports him.

## Shape the ground

**Shape the ground** in the map has tools to raise, flatten and smooth, to paint another material, and for water and grass. Look from above and click. **Save heights …** gives you a 16 bit picture for an image editor, **Load heights …** puts it back.

- Objects that stand there don't move with the ground.
- The water tool only changes how water looks. The areas where you can swim are separate.

## Your own models

Open a `.bfres.mc` file in `Model`.

1. Click **As glTF …** and open the file in Blender.
2. Change the meshes, but keep their names. New ones without a match are left out.
3. Export as glTF with the skeleton, then click **Replace with glTF …**.

Animations work the same way in their own files, the names have to match there too. The model's materials and their numbers can be edited below **Material**.

## Collision

What Link bumps into is a separate file, `.bphsh` in `Phive/Shape`. **Export glTF …** and **Replace from glTF …** work like with models. Name your meshes `Material_0`, `Material_1` and so on to choose the material.

## Change an actor's sounds and effects

`ELink2` and `SLink2` say which effects and sounds belong to which actor. Choose an entry on the left and edit its text. **Copy for another actor …** is what you want for an actor you made in the Workshop.

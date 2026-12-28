# The map, models and collision

You can move things around in the world, reshape the ground and put your own models into the game. Open the views here with **View** in the menu.

> warn: These files change the world itself. Try your mod on a save you don't need.

## The world in 3D

1. Open **View**, **3D map**. Choose **All of Hyrule**, **The Depths** or a shrine and click **Load in 3D**. The ground is there first, the models follow after a few seconds.
2. Hold the right mouse button to look around and fly with **W A S D**, **Q** and **E**. **Shift** is faster, the mouse wheel goes to what is under the mouse.
3. Click an object to select it and drag it to move it. It slides over the ground, with **Shift** it goes up and down. The arrows move it along one direction. **Turn** and **Resize** are at the top, **Ctrl** makes even steps.
4. For a new object, type its actor name on the right, click **Place** at the top and then click where it should stand. **Esc** stops.
5. The right mouse button on an object has **Duplicate** and **Delete**. **Ctrl+Z** takes back every step.
6. Select a chest to change what is in it: type a name like `diamond` next to **Inside** on the right and pick it from the list. Weapons, bows and shields can have something fused to them.
7. **Save map** writes your changes into the mod.

**Find** on the left lists the nearest objects with a name and flies there. Small cubes are things without a model, like areas and spawn points.

The rock walls and the ceiling of The Depths can only be seen from inside, so you can look down into them from above. Dark gaps between them are solid rock.

When you save, the files that belong to the objects are changed too: a moved house is solid in its new place and no longer in the old one, and a new object gets the collision of the same object elsewhere in the game.

- Enemies and people find their way with a separate file that stays as it is. They may walk against a new wall instead of around it.
- An object that the game never uses as a solid part of the world gets no collision. If the message after saving does not say **collision included**, nothing solid has changed.

## Place objects on the map

The flat map shows the same objects. What you change here also changes in 3D.

1. Open **View**, **Map** and pick a part of the world on the left. A double-click on the map loads the part under the mouse.
2. Click an object to select it, drag it to move it. Hold **Shift** while dragging to move it up and down. The right mouse button moves the view.
3. For a new object, type its actor name on the right, for example `Enemy_Bokoblin_Junior`, and click **Add**.
4. **New link …** connects two objects, for example a switch and a door.

The names are in the {{link actorlist}}. If the game runs with the debugger, you see Link on the map and **Send Link here** teleports him.

## Shape the ground

**Shape the ground** in the map has tools to raise, flatten and smooth, to paint another material, and for water and grass. Look from above and click. **Save heights …** gives you a 16 bit picture for an image editor, **Load heights …** puts it back.

- Objects that stand there don't move with the ground.
- Grass goes from 0 (none) to 255 (fully grown).
- The water tool only changes how water looks. The areas where you can swim are separate.

## Your own models

Open a `.bfres.mc` file in `Model`.

1. Click **As glTF …** and open the file in Blender.
2. Change the meshes, but keep their names. New ones without a match are left out.
3. Export as glTF with the skeleton, then click **Replace with glTF …**.

Animations work the same way in their own files, the names have to match there too. The model's materials and their numbers can be edited below **Material**.

## Collision

What Link bumps into is a separate file, `.bphsh` in `Phive/Shape`. **Export glTF …** and **Replace from glTF …** work like with models. Name your meshes `Material_0`, `Material_1` and so on to choose the material.

The ground of a piece of the map is in `.bphsc` files in `Phive/StaticCompoundBody` and works the same way. Rocks and houses are separate objects there and stay as they are.

## Change an actor's sounds and effects

`ELink2` and `SLink2` say which effects and sounds belong to which actor. Choose an entry on the left and edit its text. **Copy for another actor …** is what you want for an actor you made in the Workshop.

# File types

What the letters at the end of a file name mean, and what you can do with it here.

| Ending | What it is | In the editor |
| `.zs` | packed to save space | unpacked and packed again by itself |
| `.pack`, `.sarc`, `.blarc` | an archive, a file with files in it | open it, add, replace, delete |
| `.bgyml`, `.byml` | values: health, damage, everything | edit as text |
| `.msbt` | texts in one language | edit as text |
| `.bntx`, `.txtg` | pictures | view, replace, in `.bntx` also add and remove |
| `.bwav`, `.bars` | sounds | play, replace |
| `.ainb`, `.asb`, `.bfevfl` | AI, animations, events | edit as nodes or text |
| `.baev` | what happens during an animation | edit as text |
| `.bfres`, `.bfres.mc` | 3D models and animations | view, export and replace with glTF, materials |
| `.bphsh` | collision | view, export and replace with glTF |
| `.bphsc` | collision of a piece of the map | replace the ground, change the list of objects |
| `.bphcl`, `.bphnm` | cloth, paths for enemies | edit as text |
| `.bcett.byml` | objects in the world | the map, the 3D map |
| `TerrainArc` | the ground | the map |
| `.crbin`, `.chunk` | shape of a cave | view in 3D, export and replace with glTF |
| `.quad` | the Depths | view in 3D, export as glTF |
| `.vsts` in `CaveBounding` and `GrassStats` | outlines of caves, grass | edit as text |
| `.vsts` in `VolumeStats` | the world as a grid of cubes | text, only the details can be changed |
| `.bcul` | what the game hides while you cannot see it | edit as text |
| `.blwp` | trees that are far away, and forests | edit as text |
| `.beco` | map of areas, for example for animals and plants | edit as text |
| `.dpi` | pieces of things that break | edit as text |
| `.skybin` | colors of the sky | view and replace as picture |
| `.belnk`, `.bslnk` | effects and sounds of an actor | edit as text |
| `.bflyt`, `.bflan` | menus and their animations | edit as text |
| `.bfcpx`, `.bfotf`, `.bfttf` | fonts | view, replace |
| `.sav` | your save | change values |
| `.rsizetable` | how much memory each file needs | updated by itself |

Everything else opens in the hex editor, which shows the raw bytes. There you can search, insert and delete.

In `.bphcl` and `.bphnm` files you can copy or delete entries in a list and make names longer. `(see 0x…)` means: the same thing as at that place.

The collision of a cave is a separate file, so a changed cave needs both. The Depths are too big to show everything at once, so `C.crbin` shows them roughly. Open a single `.quad` file next to it for full detail. They cannot be replaced yet. In `.bcul` and `.dpi` files some numbers have no name, because nobody knows what they do.

Shaders (`.bfsha`, `.bnsh`) show their names, but they are finished programs for the graphics chip and cannot be changed.

## Editing values as text

Most files look like this:

```yaml
MaxLife: 25
UseExtraLife: true
Hands:
  - Left
  - Right
```

- Name, colon, space, value.
- Lines that are further to the right belong to the line above. Use spaces for that, not tabs.
- A `-` is one entry in a list.
- Something like `!u32` in front of a number is its exact kind. Leave it there.

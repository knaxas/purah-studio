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
| other `Phive` files | physics, cloth, paths for enemies | change values |
| `.bcett.byml` | objects in the world | the map |
| `TerrainArc` | the ground | the map |
| `.belnk`, `.bslnk` | effects and sounds of an actor | edit as text |
| `.bflyt`, `.bflan` | menus and their animations | edit as text |
| `.bfcpx`, `.bfotf`, `.bfttf` | fonts | view, replace |
| `.sav` | your save | change values |
| `.rsizetable` | how much memory each file needs | updated by itself |

Everything else opens in the hex editor, which shows the raw bytes. There you can search, insert and delete.

Some things don't work: the meshes of caves, the inside of particle effects (`.esetb.byml`) and shaders (`.bfsha`, `.bnsh`) can only be seen as bytes.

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

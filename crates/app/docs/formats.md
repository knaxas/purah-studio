# File types

What the letters at the end of a file name mean, and what you can do with it here.

| Ending | What it is | In the editor |
| `.zs` | packed to save space | unpacked and packed again by itself |
| `.pack`, `.sarc`, `.blarc` | an archive, a file with files in it | open it, add, replace, delete |
| `.bgyml`, `.byml` | values: health, damage, everything | edit as text |
| `.msbt` | texts in one language | edit as text |
| `.bntx`, `.txtg` | pictures | view, replace with PNG |
| `.bwav`, `.bars` | sounds | play, replace with WAV |
| `.ainb` | how enemies and shrines think | change values |
| `.asb`, `.baev` | which animation plays when | change values |
| `.bfevfl` | events: who says what, when | change values |
| `.bfres` | 3D models and animations | view only |
| `.rsizetable` | how much memory each file needs | updated by itself |

Everything else opens in the hex editor, which shows the raw bytes.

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

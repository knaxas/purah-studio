# TotK mod template (1.0.0 and 1.2.1)

Empty starting point for a code mod, based on [exlaunch](https://github.com/shadowninja108/exlaunch).
Purah Studio copies it for every new mod. It also works on its own with devkitPro and `.\build.ps1`.

| What | Where |
|---|---|
| Your code goes here, plus a small demo (L3 + R3) | `code/source/program/main.cpp` |
| Game offsets and structs | `totk.hpp` |
| Find, spawn, delete and teleport actors, check for cutscenes | `game.hpp` |
| Text and boxes on the screen | `draw.hpp` |
| Read the controller, hide buttons from the game | `input.hpp` |
| Time, weather, rupees, values from the save file, push Link | `world.hpp` |
| Remember numbers after a restart | `settings.hpp` |
| Notes about offsets, layouts and pitfalls | `docs/re-notes.md` |

Changed game files go into `romfs/`.

## Text on the screen

`OnDraw` needs a font and shaders in `romfs/Lib/sead/`. They are not part of the normal game and not included here.
Without them the mod still builds and runs, only `OnDraw` stays off.

## License

GPL-2.0, see `LICENSE`. Parts come from exlaunch and [totk-lotuskit](https://github.com/aquacluck/totk-lotuskit) by aquacluck.

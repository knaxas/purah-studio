# When something goes wrong

This happens to everyone, all the time. Go through the part that fits.

## The build failed

Look at the **Output** tab. Red lines are errors. **Click the first one** and the editor jumps to the line. Always start with the first, the others are often only a result of it.

| The message says | What it means |
| `expected ';' before ...` | A semicolon is missing, usually at the end of the line above. |
| `'s_Cuont' was not declared in this scope` | The name doesn't exist. Usually a typo. Upper and lower case matter. |
| `missing terminating " character` | A quotation mark is missing at the end of a text. |
| `expected '}' at end of input` | A curly bracket was opened and never closed. |
| `suggest parentheses around assignment` | You wrote `=` where you meant `==`. |

> tip: F8 jumps to the next problem in the file you have open.

## The build works, but nothing happens in the game

1. Did you restart the game after F5? Mods are only loaded at the start.
2. Is the right version running? Code mods only work with the version they were made for. The template and Easy mode need 1.0.0, 1.1.0, 1.1.1, 1.2.0 or 1.2.1. On any other version the mod stays off and says so in the log.
3. Is the right emulator ticked in the **Mod** menu under "F5 copies to"?
4. Is the mod turned off in the emulator? The editor can't see that.
5. Do you have several mods that change the same file? The **Testing** tab lists them under "Installed mods".

{{do testing | Open the Testing tab}}

## Enemies run on the spot

The game only lets enemies walk if its physics files know them. Purah Studio 0.2.0 and older did not add new enemies there. Build your mod again with a newer version, it repairs them on its own.

## The game crashes

1. First find out if it's your mod. Take out the last thing you changed and try again.
2. Click **Show newest log** in the Testing tab. The editor finds the crash in the log and shows the line in your code.
3. The most common reason is using something that isn't there, like Link on the title screen. Check for `nullptr` first.

If it crashes while loading near your own model: Purah Studio 0.2.0 and older could write large models in a way the game cannot read. Build your mod again with a newer version, it repairs them on its own.

If it crashes while starting, before the title screen:

- Wrong game version. By far the most common one.
- The folder `romfs/Lib/sead` is missing in your mod. It contains the font for texts on the screen.

If the loading screen never ends after you shaped the ground: Purah Studio 0.2.0 reserved too little memory for it. Build your mod again with a newer version. The grass tool of 0.2.0 also changed the color instead of the height, so take that change back and use it again.

## The game freezes

You probably have a loop that never ends, or a `static` variable inside a function. Put variables outside of functions, above `OnCalc`.

## An arm of my own 3D model is stretched or missing

Older versions of Purah Studio packed some models wrong. Delete the actor and create it again, building the mod again is not enough.

## I can't save

- **"Open a mod first"**: game files are never changed directly, your changes have to go into a mod.
- **"Not saved: Line 12"**: there's something in line 12 the editor doesn't understand. In game files that's often a letter where a number should be, or a wrong indentation.
- **"The file was changed outside the editor"**: another program saved the file. Choose which version you want to keep.

## The program crashed, is my work gone?

No. Start Purah Studio again and your unsaved changes come back.

## My text doesn't show up

Text on the screen needs a font and shaders that are not part of the normal game. We may not include them, so you have to add them once. Without them your mod still works, only `OnDraw` stays off.

1. Open the settings and look for **Text on the screen**.
2. Follow the link to totk-lotuskit, download the project as a ZIP and unpack it.
3. Click **Choose folder …** and pick the unpacked folder.
4. New mods now get the font by themselves. For an older mod, open it and click **Add font for text on the screen** in the **Mod** menu.

{{do settings | Open the settings}}

Is the font there and you still see nothing? Then check that `s_Overlay` is on. In a new mod L3 + R3 switches it.

# Playing and sharing

## On an emulator

F5 does everything. In the **Testing** tab you can start the emulator and watch its log while you play.

{{do testing | Open the Testing tab}}

## On a Switch

You need a Switch with custom firmware (Atmosphère) and an FTP program running on it.

1. Build your mod with F5 or Ctrl+Shift+B.
2. Open **Copy to the Switch (FTP)** in the Testing tab.
3. Type in the address the FTP program on your Switch shows.
4. Click **Copy built mod**, then start the game.

> warn: All mods share one folder on the Switch. If another mod has a file with the same name, it gets replaced.

## Give it to other people

Build the mod, then choose **Mod**, **Export as ZIP** and who it's for:

| Choice | What they do with it |
| For the console | unpack it to the SD card |
| For emulators | unpack it into the mod folder |
| For TKMM | open it with the mod manager TKMM, it merges several mods |

Please think of this:

- Say which game version it's for.
- Test it on a fresh save, and tell people to back up theirs.
- Only share your changes, never the game itself.
- Your mod's code is based on exlaunch, which has its own license. Keep the `LICENSE` file if you share your source code.

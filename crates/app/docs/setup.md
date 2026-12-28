# Getting ready

You need three things. If you went through the setup when you first started Purah Studio, most of this is already done.

## 1. Your unpacked game files

Purah Studio reads your own unpacked copy of Tears of the Kingdom. It has two folders:

- **RomFS** holds the data: models, texts, sounds, enemy values.
- **ExeFS** holds the program itself. The editor uses it to find out which version of the game you have.

{{do settings | Open the settings}}

Purah Studio does not unpack the game for you, and it can't download it. The folders are only read, never changed.

## 2. The tools for code mods

Only changing game files? Skip this part.

For code you need **devkitPro**. It contains the compiler, the program that turns your text into something the Switch understands. The tools page finds what you have, installs what is missing and does a real test build.

{{do tools | Open the tools page}}

> tip: "ready" on the tools page means it was really tested. "found" means it is there but nobody tried it yet.

The mod template, the skeleton every code mod starts from, is built in.

If your mod should show **text on the screen**, you also need a font that is not part of the normal game. The settings tell you where to get it. Everything else works without it.

## 3. An emulator or a modded Switch

You need somewhere to run the mod. For Ryujinx and Eden, F5 copies the mod to the right place by itself. You pick which of them in the **Mod** menu under "F5 copies to".

For a real Switch, see {{link share}}.

## Which game version?

Code mods only work with the exact versions they were made for. The mod template and Easy mode are made for **1.0.0**, **1.1.0**, **1.1.1**, **1.2.0** and **1.2.1**. Changed game files are less picky, but build them for the version you play too.

> warn: The emulator decides which version runs. If you have an update installed there, you can turn it off in the emulator to play 1.0.0.

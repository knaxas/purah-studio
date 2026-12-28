<div align="center">

<img src="assets/icon.png" width="140" alt="Purah Studio icon">

# Purah Studio

**The all-in-one mod editor for *The Legend of Zelda: Tears of the Kingdom*.**

Put your own characters into the game, rebuild Hyrule in 3D, edit game files and write C++ mods.
All in one window, with a tutorial for people who have never modded anything.

[**Download**](https://github.com/knaxas/purah-studio/releases/latest) · [First steps](#first-steps) · [What it can do](#what-it-can-do) · [File types](#supported-file-types) · [Build it yourself](#build-it-yourself)

Windows 11 · Rust · GPL-3.0 · early version

</div>

![All of Hyrule in the 3D map](assets/screenshots/hyrule.jpg)

## From a 3D model to a boss fight in three steps

You found a cool model on the internet and want to fight it? That takes a few clicks and no code. Here the Renegade Raider from Fortnite takes over the role of Ganondorf.

### 1. Choose the model

<img align="right" width="430" src="assets/screenshots/raider-workshop.jpg" alt="The Renegade Raider in the Workshop, trying out one of Ganondorf's sword attacks">

Open **Workshop → Create something new → Enemy**, pick an enemy as the template, here `Enemy_Ganondorf`, and choose your file. `.fbx`, `.glb`, `.obj`, `.blend`, `.pmx`, `.dae` and many more work (`.blend` needs Blender installed).

Purah Studio does the hard part for you:

- **No bones?** A figure in a T-pose gets a skeleton.
- **Too detailed?** This one went from 942,534 triangles to 45,000.
- **Movement** comes from the template, so it walks and fights like Ganondorf right away. You can also bring your own animations.
- **Textures, name, life and size table** are set up along the way.

The preview shows how it moves before you build anything.

<br clear="right">

### 2. Put it into the world

Type its name, click **Place** and click on the ground. When you save, the map, the physics and the save data entries are written together.

![The Renegade Raider in the 3D map](assets/screenshots/raider-map.jpg)

### 3. Press F5 and play

Purah Studio builds the mod and copies it to your emulator. This is the real game, with the boss health bar, the sword and Ganondorf's attacks:

![Link fights the Renegade Raider as a boss in Hyrule Field](assets/screenshots/raider-game.jpg)

The short grass, the blue sky and the time of day are from the same mod. The grass was cut with the ground tool, the other two are ready-made functions from Easy mode.

## What it can do

### Build the world

Fly through all of Hyrule, the Depths and every shrine. Move, turn, copy and delete things with the mouse, and their collision comes along. Shape the ground, paint it, and change water and grass.

| The Depths | A chest in a shrine, with its content |
|---|---|
| ![The Depths in 3D](assets/screenshots/depths.jpg) | ![A selected chest in a shrine](assets/screenshots/shrine.jpg) |

### Make mods without coding

**Easy mode** has ready-made functions: endless stamina, hearts as a number, spawn something with a button, always the same weather. Add one, set the values, done. You can also build your own “when this happens, do that” rules.

![Easy mode next to the code it writes](assets/screenshots/easy-mode.png)

### Or write real C++

The editor knows the game: suggestions, renaming, quick fixes, and errors that take you to the right line. One build runs on game versions 1.0.0 to 1.2.1 (not 1.1.2).

![The code editor with suggestions](assets/screenshots/code.png)

### Look inside the game

| Models, materials and animations | AI, animations and events as nodes |
|---|---|
| ![A Lynel in the model viewer](assets/screenshots/model.jpg) | ![An AI file in the node editor](assets/screenshots/nodes.png) |

### Learn it from zero

Press **F1**. The documentation starts at "what is a mod" and ends at your own hooks, with small demos to click on. The list of known offsets has a search and shows how sure each one is.

| Documentation | Offsets |
|---|---|
| ![The built-in documentation](assets/screenshots/documentation.png) | ![Searchable list of known offsets](assets/screenshots/offsets.png) |

### And the rest

| | |
|---|---|
| **Game files** | Texts, enemy values, weapons, pictures, sounds, menus and your save. Open, change, save. The original stays untouched. |
| **Workshop** | New weapons, armor, chests, enemies and items. Change one value in many files, check a mod for mistakes, merge it with another. |
| **Blender** | Models, animations, collision and caves go out as glTF and come back in. |
| **Patches and cheats** | Change single instructions without a compiler. |
| **Reverse engineering** | Search symbols, read the game's code, create hooks and move offsets to another game version. |
| **Testing** | Works with Ryujinx and Eden. Log, crash address lookup and a debugger are built in, and you can teleport or spawn things in the running game. |

## Supported file types

<details>
<summary><b>Show the list</b></summary>

| Files | Support |
|---|---|
| `.byml`, `.bgyml`, `.msbt`, `.aamp`, `.rsizetable` | edit as text |
| `.sarc`, `.pack`, `.blarc`, `.zs` | open, add, replace, delete |
| `.bntx`, `.txtg` | view, replace, convert, add pictures to `.bntx` |
| `.bwav`, `.bars` | play, replace with WAV, MP3, OGG, FLAC, M4A or AIFF |
| `.ainb`, `.asb`, `.bfevfl` | node editor and text |
| `.baev`, `.belnk`, `.bslnk`, `.bflyt`, `.bflan` | edit as text |
| `.bfres`, `.bfres.mc` | view, exchange meshes and animations as glTF, FBX and others, edit materials |
| `.bphsh`, `.bphsc` | view, exchange as glTF, FBX, OBJ and others |
| `.bcett.byml`, terrain | 3D world editor, map editor |
| `.bphcl` (cloth), `.bphnm` (paths of enemies) | edit as text, lists can grow and shrink |
| `.sav` | change values |
| `.bfotf`, `.bfttf`, `.bfcpx` | view, replace |
| `.crbin`, `.chunk` | view caves in 3D, exchange as glTF |
| `.quad` | view the Depths in 3D, export as glTF |
| `.vsts`, `.bcul`, `.blwp`, `.beco`, `.dpi` | edit as text |
| `.skybin` | view and replace as picture |
| `.webm` | replace, other formats need ffmpeg |
| `.bfsha`, `.bnsh` | show the names inside |
| everything else | hex editor |

</details>

## Install

### The easy way: download the program

1. Open the [latest release](https://github.com/knaxas/purah-studio/releases/latest) and download `purah-studio-windows.zip`.
2. Unpack it and start `purah-studio.exe`. There is nothing to install.
3. The setup asks for your game folders and shows the rest.

Windows may warn you about an unknown publisher, because the program is not signed. Choose **More info → Run anyway** if you trust it, or build it yourself.

### Build it yourself

You need [Rust](https://rustup.rs) 1.95 or newer with the MSVC toolchain.

```sh
git clone https://github.com/knaxas/purah-studio.git
cd purah-studio
cargo run --release
```

The finished program is `target/release/purah-studio.exe`.

## What you need

| For | You need |
|---|---|
| Everything | Windows 11 and your own unpacked copy of the game (RomFS and ExeFS). Purah Studio can't unpack or download it. |
| Playing your mod | an emulator or a modded Switch |
| C++ mods and Easy mode | [devkitPro](https://devkitpro.org) with Switch support in its default folder. The Tools page can install it. |
| Text on the screen in your mod | a font and shaders that are not part of the normal game and not included here. **Settings → Text on the screen** shows where to get them. Without them your mod works, but its text stays invisible. |

You don't need Rust if you download the program. The mod template is built in.

## First steps

1. Choose your game folders in the setup.
2. Create a mod with **File → New mod**.
3. Change something and press **F5**.
4. Stuck? Press **F1**.

## Good to know

- Code mods only fit the game versions they were made for. The template and Easy mode know **1.0.0**, **1.1.0**, **1.1.1**, **1.2.0** and **1.2.1**, one build runs on all of them.
- Offsets for the later versions are listed too, but most of them were only checked in the code and not in the game. The list shows how sure each one is.
- Your game files are only read, never changed.
- The program only goes online when you ask it to.

## Command line

`purah-studio-cli.exe` does many of these things without a window, for scripts for example. `purah-studio-cli help` lists everything.

```sh
purah-studio-cli grep MaxLife Bokoblin
purah-studio-cli --mod MyMod set "Pack/Actor/Enemy_//Life/" MaxLife *2
purah-studio-cli gltf Model/Armor_001.Armor_001_Head_A.bfres.mc link.glb
purah-studio-cli show progress.sav > save.txt
```

## Project layout

| Folder | What's inside |
|---|---|
| `crates/app` | the window, the editor and the documentation |
| `crates/formats`, `crates/media`, `crates/model` | game files, pictures, sounds and models |
| `crates/project`, `crates/build` | mods, Easy mode, building and patches |
| `crates/cli` | the command line program |
| `crates/symbols`, `crates/lsp` | offsets, hooks and code suggestions |
| `crates/emulator`, `crates/toolchain` | testing and tools |
| `crates/gamedump` | detects the game version |
| `data` | list of game versions and tools |
| `meshdec` | a separate program that unpacks the meshes of models |
| `template` | the skeleton for new code mods, built into the program |

Run the tests with `cargo test --workspace`. Tests that need real game files are skipped unless `PURAH_TEST_DUMPS` points to them.

## Thanks

- [totk-lotuskit](https://github.com/aquacluck/totk-lotuskit) by aquacluck, where some of the names, offsets and the on-screen text trick come from
- [MeshCodec](https://github.com/dt-12345/MeshCodec) by dt-12345, the base of `meshdec`
- [exlaunch](https://github.com/shadowninja108/exlaunch), the base of the mod template
- [Ghidra](https://github.com/NationalSecurityAgency/ghidra), [clangd](https://clangd.llvm.org) and [egui](https://github.com/emilk/egui)

## License

Purah Studio is licensed under the [GPL-3.0](LICENSE). You can use, change and share it, as long as your version stays open too.

The mod template in `template/` is a separate work under the [GPL-2.0](template/LICENSE), based on exlaunch and totk-lotuskit. Mods made with it fall under the GPL-2.0 as well, so share their source code when you publish them.

`meshdec/` is also separate and under the [GPL-2.0](meshdec/LICENSE), because it is based on MeshCodec. Purah Studio only starts it as its own program. If you build the project yourself, build it with `cargo build --release` in that folder and put `meshdec.exe` next to `purah-studio.exe`. Without it, models can't be shown.

Code that Purah Studio writes into your mod, like Easy mode functions and the examples from the documentation, may be used under any license you like.

## Legal

This is an unofficial fan project. It is not made, supported or approved by Nintendo. *The Legend of Zelda* and *Tears of the Kingdom* are trademarks of Nintendo. This repository contains no game files and no keys. Please only use files from a game you own.

The screenshots show content from the game, which belongs to Nintendo. The Renegade Raider and *Fortnite* belong to Epic Games. The model is only an example and is not included. If you share a mod, make sure you are allowed to share the models in it.

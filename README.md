<div align="center">

<img src="assets/icon.png" width="140" alt="Purah Studio icon">

# Purah Studio

**A mod editor for *The Legend of Zelda: Tears of the Kingdom*.**
Game files, C++ code and testing in one window, with a tutorial for people who have never modded anything.

Windows 11 · Rust · early version

</div>

![The built-in documentation](assets/screenshots/documentation.png)

## What it can do

| | |
|---|---|
| **Edit game files** | Texts, enemy values, weapons, pictures, sounds, menus and your save. Open, change, save. The original stays untouched. |
| **Workshop** | Create new items and enemies, change one value in many files, check a mod for mistakes, merge it with another. |
| **Build the world** | A map to place objects and shape the ground. Models, animations and collision go to Blender and back as glTF. |
| **AI and events** | Node editor for enemies, animations and cutscenes. |
| **Write C++ mods** | Editor with suggestions, renaming, quick fixes and a build button. An error takes you to the right line. |
| **Patches and cheats** | Change single instructions without a compiler. |
| **Easy mode** | Ready-made functions and your own “when this, then that” rules, no coding needed. |
| **Find offsets** | Search symbols, read the game's code, create hooks and move offsets to another game version. |
| **Test** | F5 builds the mod and copies it to Ryujinx or Eden. Log, crash address lookup and a debugger are built in, and you can teleport or spawn things in the running game. |
| **Learn** | Press F1. It starts at "what is a variable" and ends at your own hooks, with demos to click on. |

<details>
<summary><b>Supported file types</b></summary>

| Files | Support |
|---|---|
| `.byml`, `.bgyml`, `.msbt`, `.aamp`, `.rsizetable` | edit as text |
| `.sarc`, `.pack`, `.blarc`, `.zs` | open, add, replace, delete |
| `.bntx`, `.txtg` | view, replace, convert, add pictures to `.bntx` |
| `.bwav`, `.bars` | play, replace with WAV, MP3, OGG, FLAC, M4A or AIFF |
| `.ainb`, `.asb`, `.bfevfl` | node editor and text |
| `.baev`, `.belnk`, `.bslnk`, `.bflyt`, `.bflan` | edit as text |
| `.bfres`, `.bfres.mc` | view, exchange meshes and animations as glTF, edit materials |
| `.bphsh` | view, exchange as glTF |
| `.bcett.byml`, terrain | map editor |
| other physics and navigation files, `.sav` | change values |
| `.bfotf`, `.bfttf`, `.bfcpx` | view, replace |
| cave meshes, particles (binary part), shaders | hex editor only |
| everything else | hex editor |

</details>

<details>
<summary><b>Another screenshot: the offset list</b></summary>

![Searchable list of known offsets](assets/screenshots/offsets.png)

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

- Code mods only fit the game versions they were made for. The template and Easy mode know **1.0.0** and **1.2.1**, one build runs on both. 1.2.1 was only checked in the code and not in the game.
- Offsets for 1.2.1 are listed too, but most of them were only checked in the code and not in the game. The list shows how sure each one is.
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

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
| **Edit game files** | Texts, enemy values, weapons, pictures and sounds. Open, change, save. The original stays untouched. |
| **Write C++ mods** | Editor with suggestions, error display and a build button. An error takes you to the right line. |
| **Easy mode** | Ready-made functions to click together, no coding needed. |
| **Find offsets** | Search symbols, read the game's code, create hooks and move offsets to another game version. |
| **Test** | F5 builds the mod and copies it to Ryujinx or Eden. Log, crash address lookup and GDB are built in. |
| **Learn** | Press F1. It starts at "what is a variable" and ends at your own hooks, with demos to click on. |

<details>
<summary><b>Supported file types</b></summary>

| Files | Support |
|---|---|
| `.byml`, `.bgyml`, `.msbt` | edit as text |
| `.sarc`, `.pack`, `.blarc`, `.zs` | open, add, replace, delete |
| `.bntx`, `.txtg` | view, replace with PNG |
| `.bwav`, `.bars` | play, replace with WAV |
| `.ainb`, `.asb`, `.baev`, `.bfevfl` | change values |
| `.bfres` | view only |
| `.rsizetable` | updated automatically |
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

- Code mods only fit one exact game version. Easy mode is made for **1.0.0**.
- Offsets for 1.2.1 are listed too, but most of them were only checked in the code and not in the game. The list shows how sure each one is.
- Your game files are only read, never changed.
- The program only goes online when you ask it to.

## Project layout

| Folder | What's inside |
|---|---|
| `crates/app` | the window, the editor and the documentation |
| `crates/formats`, `crates/media` | game files, pictures and sounds |
| `crates/project`, `crates/build` | mods, Easy mode and building |
| `crates/symbols`, `crates/lsp` | offsets, hooks and code suggestions |
| `crates/emulator`, `crates/toolchain` | testing and tools |
| `crates/gamedump` | detects the game version |
| `data` | list of game versions and tools |
| `template` | the skeleton for new code mods, built into the program |

Run the tests with `cargo test --workspace`. Tests that need real game files are skipped unless `PURAH_TEST_DUMPS` points to them.

## Thanks

- [totk-lotuskit](https://github.com/aquacluck/totk-lotuskit) by aquacluck, where some of the names, offsets and the on-screen text trick come from
- [exlaunch](https://github.com/shadowninja108/exlaunch), the base of the mod template
- [Ghidra](https://github.com/NationalSecurityAgency/ghidra), [clangd](https://clangd.llvm.org) and [egui](https://github.com/emilk/egui)

## License

Purah Studio is licensed under the [GPL-3.0](LICENSE). You can use, change and share it, as long as your version stays open too.

The mod template in `template/` is a separate work under the [GPL-2.0](template/LICENSE), based on exlaunch and totk-lotuskit. Mods made with it fall under the GPL-2.0 as well, so share their source code when you publish them.

Code that Purah Studio writes into your mod, like Easy mode functions and the examples from the documentation, may be used under any license you like.

## Legal

This is an unofficial fan project. It is not made, supported or approved by Nintendo. *The Legend of Zelda* and *Tears of the Kingdom* are trademarks of Nintendo. This repository contains no game files and no keys. Please only use files from a game you own.

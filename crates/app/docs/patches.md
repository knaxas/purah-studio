# Patches and cheats

Sometimes you only want to change one instruction in the game. That needs no compiler and no devkitPro, and it works together with every kind of mod.

## A patch

Choose **Mod**, **Patches …**. You get a file with an example in it. Every line has an offset and what should stand there:

```text
@version 1.0.0
@enabled
00123450 nop
00123454 mov w0, #1
00123458 1F2003D5
```

- The offsets here are made up, don't use them. How to find real ones is in {{link find}}.
- `@version` says which game version the offsets are for. One file can have several, every version only uses its own part.
- Behind the offset you write an instruction, the bytes as hex, or a text in `"`.
- Jumps go to offsets too: `b 0x123454`.
- Everything behind `//` is ignored.

Press F5. A patch the editor doesn't understand stops the build and tells you the line.

These instructions work: `nop`, `ret`, `b`, `bl`, `br`, `blr`, `b.eq` and the other conditions, `cbz`, `cbnz`, `tbz`, `tbnz`, `mov`, `movz`, `movk`, `movn`, `add`, `sub`, `mul`, `cmp`, `cset`, `csel`, `ldr`, `str` with their `b` and `h` forms, `fmov`, `fadd`, `fsub`, `fmul`, `fdiv`. For everything else write the bytes.

> tip: Two useful ones: `ret` at the start of a function switches it off, and `mov w0, #1` followed by `ret` makes it always say yes.

Patch files from other people (`.pchtxt`) work too, put them into the `patches` folder of your mod.

## Cheats

**Mod**, **Cheats …** makes a file for cheat codes in the format of Atmosphère. It's named after the game version, the build gives it the right name for the console.

## Change the running game

No file at all, only for trying things. Connect the debugger in the **Testing** tab, then open **Live**. You can see where Link is and teleport him, spawn something, set his hearts and the time, change the weather and give him rupees.

{{do testing | Open the Testing tab}}

> warn: This works by stopping the game for a moment and calling one of its functions. Save before you use it.

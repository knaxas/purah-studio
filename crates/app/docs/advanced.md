# Hooks: listening in on the game

So far you call the game. With a **hook** the game calls you. You put your code in front of one of its functions, and when the game wants to run it, it lands at your code first.

## See what it does

The game's function here takes hearts away when Link gets hit. Choose what your hook does, then let a Bokoblin hit him:

{{demo hook}}

`Orig(...)` runs the original function. You decide if, when and with which numbers.

## The three kinds

| Kind | What it does |
| Trampoline | Your code runs, and you can call the original. Use this one first. |
| Replace | The original never runs, only yours. |
| Inline | Your code runs in the middle of a function and sees the registers. |

`OnCalc`, `OnInput` and `OnDraw` are hooks too. Look at the bottom of `main.cpp`.

## Make one

1. Find the function in the {{link offsetlist}}, for example `Glide_enter`. It runs when Link opens the paraglider.
2. Click **Create hook** there, or the button below.
3. Give it a name, `OpenGlider` for example, and click **Insert into main.cpp**. The editor writes everything into your main.cpp.
4. Write your code into it, before or after `Orig`.

{{do hook:0x01d0c8dc | Hook the paraglider}}

```cpp
HOOK_DEFINE_TRAMPOLINE(OpenGlider) {
    static void Callback(void* node) {
        Logging.Log("Here we go!");
        Orig(node);
    }
};
```

## Rules that save you hours

- The brackets have to match the original exactly. If it gives something back, you have to give something back too.
- Keep it short. Some functions run thousands of times per frame.
- Many functions work for **all** actors. Check whether it's about Link before you do something.
- There's only room for about 40 hooks. More need a bigger `JitSize` in `setting.hpp`.
- Don't use `x17` in an inline hook, it gets overwritten.

## Moving a mod to another version

In the Symbols tab, **Transfer offsets to another version** looks for the same functions in the other version. It only ticks the ones it's sure about. Check the others yourself, a wrong address crashes the game.

## Reading the game's code

Ghidra can turn the game's program back into something that looks like C++. You start it with **Analyze game code** in the Symbols tab. It takes several hours, but only once per version.

## Watching the game while it runs

Under **Debugger (GDB)** in the Testing tab you can pause the game, stop at an address, go on step by step and look at the registers and the memory. A breakpoint can have a condition, and you can watch values while the game runs. In Ryujinx you have to turn on the GDB stub first, in the settings under Debug.

For a change of only one or two instructions you don't need a hook, see {{link patches}}.

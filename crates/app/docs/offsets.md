# Offsets from zero

Everybody talks about offsets, nobody explains them. It's simple: **an offset says how far it is from the start.** "The bakery is 300 meters from the beginning of the street" is an offset.

## There are two kinds

| Question | Address in the program | Field inside a thing |
| Looks like | `0x009dcda4`, long | `0x2ac`, short |
| Counted from | the start of the game's program | the start of the thing, for example Link |
| Answers | where is this function? | where in Link is his position? |
| List | {{link offsetlist}} | {{link fieldlist}} |
| In code | `totk::Resolve<...>(0x009dcda4)` | `address + 0x2ac` |

## Why not just use the real address?

Because it's a different one every time you start the game. The game gets loaded to some free place in memory. Only the distance from the start stays the same. `totk::Resolve` adds the two for you:

{{demo base}}

## Three things you can do with a program address

1. **Call it.** It's a function, and you want it to run. Like `Push` in {{link link}}.
2. **Hook it.** You want to know when the game runs it, or change what it does. See {{link advanced}}.
3. **Read it.** It's not a function but data, for example where a manager lives. They're marked as "data" in the list.

To call a function you also have to know what goes into the brackets. This is what the `using` line is for: it describes the function to the compiler. If you get that wrong, the game crashes, so copy it from the list.

## Why they break with every update

Imagine someone builds a new house at the start of the street. Everything behind it moves. An update does the same, so after an update **every** address is different. Fields move less often, but they do: since 1.1.0 everything in an actor sits 8 further back.

If your mod crashes right at the start, the version is almost always the reason.

> tip: The editor warns you when an offset in your code belongs to another version. If it isn't sure what it is, it says nothing.

## How sure are we?

In the lists every entry has a dot:

- **used**: it works in a mod we have played.
- **read**: we found and checked it in the game's code, but didn't try it in a mod here.
- **not sure**: careful, this one is a good guess.

Some names and addresses come from the great work of the totk-lotuskit project by aquacluck. The rest was found and checked with Ghidra.

## One mod for every version

An address is different in every version of the game. In your code you can write all of them down, the mod takes the right one while it runs:

```cpp top
constexpr totk::ByVersion EquipChangeState{0x00fabc50, 0x00fdcd00, 0x00fd76c0, 0x00fc7c84, 0x00fa905c}; // 1.0.0, 1.1.0, 1.1.1, 1.2.0, 1.2.1
```

`EquipChangeState` now works everywhere you would use a number, also in `InstallAtOffset`. The template does the same with everything in `totk.hpp`. It always needs all five numbers, "Copy as code" in the {{link offsetlist}} gives you the finished line. Fields can move too: since 1.1.0 everything in an actor from its name on sits 8 bytes further back.

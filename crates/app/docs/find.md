# Find an offset yourself

You want something that isn't in the list? Here's how to look for it, from easy to hard. Stop as soon as you've found it.

## 1. Look in the lists

First {{link offsetlist}}, then {{link fieldlist}}. Search for what it does, in English. "weather", "bow", "pause".

## 2. Ask the Symbols tab

It knows far more names than the list here, if you have the symbol data or a Ghidra project. Type a part of the name, the results show the offset for each version.

{{do symbols | Open the Symbols tab}}

Good words to try: `Mgr` for managers, `request` for "please do this", `set` and `get` for changing and reading something, `calc` for things that run every frame.

## 3. Use the AI nodes

This is our best trick. Enemies, bosses and quests in TotK are controlled by small blocks called **AI nodes**, and their names are still in the game. They read like a wish list:

| Node | What it does |
| `OneShotChemicalRequestStrikeLightningTo` | lightning strikes someone |
| `OneShotEquipmentUserRequestDrop` | drop the weapon |
| `OneShotModelSetVisible` | make something invisible |
| `QueryGetLife` | how many hearts? |
| `QueryWeather` | what's the weather? |
| `ExecutePlayerParasailGlide` | Link glides |

`OneShot` does something once, `Query` asks something, `Execute` runs for a while. Somewhere behind the node there's always the function that really does it. That's how we found the hearts, the lightning and the weapons.

1. Search the `.ainb` files for a word, for example `Weather`. They're full of node names.
2. Find that name in Ghidra (Search, For Strings).
3. See who uses it, then look at the functions next to it.
4. The node's code is short. The function it calls is the one you want.

{{do files:.ainb | Show me AI files}}

## 4. Read the code

Put the cursor on an offset in your code and press **F12**. You see what the game does there, in something that looks like C++. Some help for reading it:

| You see | It means |
| `param_1` | the first thing in the brackets, usually "myself" |
| `*(float *)(param_1 + 0x2ac)` | the field at 0x2ac, a number with a point |
| `FUN_00a5fdf8(...)` | a function without a name, the number is its offset |
| `DAT_046479e0` | data without a name, often a manager |
| `if (x == 0) return` | is there something at all? |

{{do code:0x0069a18c | Look at the teleport function}}

## 5. Test it

Never believe an offset before you've seen it work. The easiest test is to write it into the log:

```cpp calc
if (s_Player != nullptr && s_Frame % 60 == 0) {
    const totk::Vec3f pos = totk::ActorPos(s_Player);
    Logging.Log("%s is at %.1f %.1f %.1f", totk::ActorName(s_Player), pos.x, pos.y, pos.z);
}
```

Start the game, walk around and watch the log in the Testing tab. If the numbers change when you walk, it's right. If you see 0 or something like 1.4e-38, it's wrong.

{{do testing | Open the Testing tab}}

Then write down what you've found, and how you know. In half a year you'll be happy about it. Our template has `docs/re-notes.md` for that.

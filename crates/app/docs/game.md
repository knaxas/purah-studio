# How TotK is built

You can code a little, or you did the blue tab. Now we look at the game itself. This page is the map, the next ones go into the rooms.

## The big picture

| Part | What it is | How you change it |
| **RomFS** | the data: texts, models, sounds, how much health a Bokoblin has | edit the file |
| **ExeFS** | the program: what happens when you hit the Bokoblin | write code that hooks in |

Ask yourself: is it a **number or a text**? Then look in the files first, that's much easier. Is it a **rule**, something like "when this, then that"? Then you need code.

| I want … | Where |
| a Bokoblin with 500 health | files, {{link files}} |
| another name for an item | files |
| hearts that go down over time | code, {{link link}} |
| rain when I press a button | code, {{link world}} |
| a new picture on a shield | files, {{link media}} |

## Nobody gave us the source code

The people at Nintendo wrote the game in C++ too, but we only have the finished program. All names are gone, what's left is about 178,000 functions without a name tag. Modders looked at them one by one and wrote down what they do. That's why modding feels like detective work, and why there are lists of **offsets**.

## The people who work here

The game is run by many **managers**. Each one takes care of one thing, and there's only one of each. If you want something, you ask the right manager:

| Manager | Takes care of |
| ActorMgr | everything that stands, walks or lies around |
| SceneModule | what is loaded right now, the way to Link |
| WorldManagerModule | time, weather, fog |
| EventMgr | cutscenes and talking |
| PauseMgr | is the game paused, and who wanted that |
| GameDataMgr | everything in your save file |
| PouchMgr | Link's bag |

Where they live is in the {{link offsetlist}}. A manager's address usually ends in `sInstance`, which means "the one and only".

## What our template already does for you

Every new mod comes with a few helpers, so you don't have to talk to the managers yourself:

| You write | It does |
| `s_Player` | this is Link |
| `game::FindResidentActor("Player")` | looks him up |
| `game::RequestSpawn(name, pos, rot)` | makes something appear |
| `game::SetTransform(actor, pos, rot)` | teleports it |
| `game::Delete(actor)` | makes it disappear |
| `game::IsEventPlaying()` | is a cutscene running? |
| `totk::ActorPos(actor)` | where is it? |
| `totk::ActorName(actor)` | what is it called? |
| `totk::Resolve<...>(offset)` | turns an offset into a real address |

{{do main | Open main.cpp of my mod}}

## One thing before you start

> warn: Code mods only fit the versions they were made for. Our template knows **1.0.0**, **1.1.0**, **1.1.1**, **1.2.0** and **1.2.1** and notices by itself which one is running. Everything in the green tab uses 1.0.0 numbers unless it says something else.

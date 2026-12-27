# Everything is an actor

Link is an actor. So is a Bokoblin, an apple, a tree, a door, the sword on Link's back and the arrow in the air. If you understand actors, you understand half of the game.

## What an actor is

An **actor** is one thing in the world. It has a name, a place and a list of **components**. Components are its abilities: something with a life component can be hurt, something with a chemistry component can burn. A rock has few of them, Link has a lot.

{{demo actor}}

## Names

Every actor has an internal name, and it's often not the one you know. A Cucco is `Animal_Kokko_A`, a Lynel is `Enemy_Lynel_Junior`. The beginning tells you what it is:

| Starts with | What |
| `Enemy_` | enemies |
| `Animal_` | animals, also fairies |
| `Npc_` | people you can talk to |
| `Weapon_` | swords, bows, spears, shields |
| `Armor_` | clothes |
| `Item_` | things you collect |
| `GameRomHorse` | horses |
| `SpObj_` | Zonai devices |
| `DgnObj_` | things in shrines and temples |
| `TwnObj_`, `FldObj_`, `SkyObj_`, `MinusObj_` | towns, the ground, the sky, the depths |

Behind enemies comes the strength: `Junior`, `Middle`, `Senior`, `Dark`. That's red, blue, black and silver for a Bokoblin.

Find any of the 15,000 names here: {{link actorlist}}

## The life of an actor

1. Somebody asks for it. The map does that when you get close, or your mod with `game::RequestSpawn`.
2. The game loads it in the background. That takes a few frames, sometimes seconds.
3. It exists. Now it has an address and you can use it.
4. It goes away, because it died, was picked up or is too far away.

This is why two things surprise everyone at first:

- After `RequestSpawn` the actor is **not there yet**. If you need it, ask `game::ResolveSpawned` in every frame until you get something.
- An actor you remembered may be **gone**. Its address is then empty or belongs to something else. Link is the exception, he stays, but look him up again after loading.

## Good to know when spawning

- Some enemies only come out at night, like Keese and Stal enemies. Many have a version that ends in `_AllDay`.
- `Enemy_Sandworm` (Molduga) crashes the game outside the desert.
- Enemies can only walk where the map has a walking net. On things you spawned yourself they just turn around on the spot.
- Lots of enemies at once make the game slow. We stop at about 40.

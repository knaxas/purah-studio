# Changing texts, enemies and weapons

Most of the game is numbers and texts in files. You find the file, change a number, press F5. No code at all.

> game: Everything on this page works with every version of the game. You need an open mod, because that's where your changes are saved.

## Change a text

Let's rename "New Game" on the title screen.

1. Open or create a mod. **Game files only** is enough for this.
2. Click the button below. It searches the game files for the American English texts.
3. Click the `+` in front of the result, then click `LayoutMsg/Title_00.msbt`.
4. You see four lines. Change the one that says `New Game`.
5. Press **Ctrl+S** to save, then **F5** to copy the mod.

{{do files:Mals/USen | Find the texts}}

```text
0002: Options
0000: Let's go!
0003: amiibo
0001: Continue
```

The first letters of the file name are the language. Use the one your game runs in:

| File starts with | Language |
| USen | English (America) |
| EUen | English (Europe) |
| EUde | German |
| EUfr, USfr | French |
| EUes, USes | Spanish |
| EUit | Italian |
| JPja | Japanese |

Item names are in `ActorMsg/PouchContent.msbt` in the same archive. Search there for `Weapon_Sword_070_Name` and you can give the Master Sword a new name.

> warn: Things in double curly brackets like {{0.3 0100}} are commands for the game, for example a color or a pause. Leave them alone unless you know what they do.

## Make an enemy stronger

Every enemy, animal and item has its own archive in `Pack/Actor`. A normal red Bokoblin has 25 health.

1. Click the button below.
2. Click the `+` to open the archive.
3. Open `Life/LifeParameters/Bokoblin_Junior.game__life__LifeParameters.bgyml`.
4. Change `MaxLife: 25` to `MaxLife: 500`.
5. Save, press F5, find a Bokoblin. Good luck.

{{do files:Enemy_Bokoblin_Junior.pack | Find the Bokoblin}}

```yaml
LifeGameDataSyncParam: ''
MaxLife: 500
MaxLifeAlternateSettings: {}
UseBreakLife: false
UseExtraLife: true
```

## Change the Master Sword

{{do files:Weapon_Sword_070.pack | Find the Master Sword}}

| What | File inside the archive | Line |
| Damage | `Component/WeaponParam/Weapon_Sword_070...bgyml` | `BaseAttack: 30` |
| Durability | `Life/LifeParameters/Weapon_Sword_070...bgyml` | `MaxLife: 40` |

Yes, durability is called life. For the game a weapon that breaks is simply dead.

## Find other things

The game uses its own names, and some of them are Japanese. A few you will need often:

| In the game | Name in the files |
| Bokoblin | `Enemy_Bokoblin_Junior` (red), `_Middle` (blue), `_Senior` (black) |
| Moblin | `Enemy_Moriblin_` |
| Lynel | `Enemy_Lynel_` |
| Gibdo | `Enemy_Zombie_` |
| Cucco | `Animal_Kokko_` |
| Apple | `Item_Fruit_A` |
| Diamond | `Item_Ore_A` |
| Swords, big swords, spears | `Weapon_Sword_`, `Weapon_Lsword_`, `Weapon_Spear_` |

To go from an item name to its file, open `ActorMsg/PouchContent.msbt`, press Ctrl+F and search for the name you know. The label in front of it is the file name.

## Undo, compare, start over

- **Ctrl+Z** undoes your last steps.
- Right-click a file and choose **Compare with original** to see what you changed.
- Right-click and choose **Reset** to get the original back.
- Tick **Only changed** in the Game files tab to see everything your mod changes.

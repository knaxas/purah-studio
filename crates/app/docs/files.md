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

> warn: Things in double curly brackets are commands for the game. You can use {{color 0}} and {{color end}}, {{size 80}} for the size in percent, {{page}} for a new page and {{anim Name}} for a gesture. Leave the ones with numbers like {{0.3 0100}} alone.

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

## The Workshop

For everyday changes you don't have to look for files. Under **View**, **Workshop** you can:

- edit the values of an item or enemy as a form,
- see **Your actors**: everything that exists only in your mod, with its name and place on the map. Click one to change it,
- **create something new**: a weapon, bow, shield, armor, chest, enemy, item or object (see below),
- change one value in many files at once, like all Bokoblins,
- find out where a name is used,
- check your mod for mistakes,
- import another mod and merge it with yours, entry by entry.

### Create something new

1. Choose what it should be and search for a template. You can type the name from the game, like `Master Sword`.
2. Give it a **New name** for the files and a **Shown name** for the game.
3. Set the values. Which ones you see depends on the template. Weapons also have a **Special effect**, for example one that comes back when thrown.
4. **Own model and textures** copies the look, so changes in Blender do not touch the original. With **Looks like** it takes the look of something else of the same kind. If that has other bones, it is fitted onto the template.
5. **3D model** puts any model from the internet onto your copy, see below.
6. **Put it on the map** takes the same numbers as the map in the game. A chest also gets its content here. Close to villages the game removes enemies when you come near, you get a warning then.

The result lists all new files. Loot, attacks and everything else are under **Edit values**.

Some enemies and dyed armor switch between several color textures. The result tells you which ones still come from the original.

### Use any 3D model

Drag a `.glb`, `.gltf`, `.vrm`, `.fbx`, `.obj`, `.dae`, `.pmx`, `.stl` or `.zip` file into the window while **Create something new** is open, or click **Choose a 3D model …**. Purah Studio does the rest:

- it finds arms, legs and head, even if the bones have other names, and fits them onto the bones of the template. Your model then moves and fights like the template.
- it puts all pictures onto one texture and shows you the result. Drag the picture to turn it.

What works best:

- Use `Enemy_Bokoblin_Junior` as template. Horns are separate items, tick **Remove the horns** to get rid of them.
- **Own proportions** is on from the start: arms and legs stay as long as in your model, and the bones of the template change instead. Without it your model is stretched to the template, which looks odd with the long arms of a Bokoblin.
- Yiga like `Enemy_Assassin_Junior` are built like a human, but the game removes them right away if they see nobody when they appear. You get a warning then.
- Models without bones should stand upright with their arms stretched out to the sides. For weapons and objects you can turn and resize the model until it fits.
- Big models are reduced to about 45,000 triangles on their own. For far away there are simpler versions.
- **Own movements** uses the animations of your file instead of those of the template. Only then extra bones, for example for hair or a cape, move along. Without them the hair stays stiff on the head.
- Pictures that are not inside the file belong next to it or into a folder called `textures`.

See-through parts become solid, and only the colors are taken over, not the shine. Only publish models that you are allowed to share.

## AI, events and animations

`.ainb`, `.asb` and `.bfevfl` files have a **Nodes** view next to the text. You can move, copy, link and delete nodes there.

## Menus

Menus are `.blarc.zs` archives in `UI/LayoutArchive`. In the text of a `.bflyt` file you can move and resize its parts. To add one, copy an existing part and give it a new name.

## Your save file

Open a copy of your `progress.sav` with Ctrl+O. You can change the values as text.

> warn: Keep the original. A wrong value can make a save unusable.

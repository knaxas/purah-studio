# Everything about Link

Short answer to the most common question: Link is called `Player`, and in your mod he is `s_Player`.

## Where s_Player comes from

The template looks for him about once per second and writes him into this variable. It's a pointer, a note with Link's address:

```cpp
totk::ActorBase* player = game::FindResidentActor("Player");
```

> warn: On the title screen and while loading `s_Player` can be empty. Every piece of code that touches Link starts with `if (s_Player != nullptr)`.

## Cheat sheet

| I want | Write |
| where Link is | `totk::ActorPos(s_Player)` |
| only his height | `totk::ActorPos(s_Player).y` |
| where he looks | `totk::ActorRot(s_Player)` |
| teleport him | `game::SetTransform(s_Player, pos, rot)` |
| his hearts | `Hearts(s_Player)`, see below |
| push him | `Push(s_Player, speed)`, see below |

One step in x, y or z is about one meter. Shrines are their own little maps close to 0, 0, 0.

## The way to his hearts

Hearts aren't stored in Link directly. You have to follow a few notes. Click through it, and try the other goals too:

{{demo path}}

## Hearts in your mod

First a small helper that follows a note, but only if there's really something there:

```cpp top
uintptr_t Follow(uintptr_t address) {
    auto* note = reinterpret_cast<uintptr_t*>(address);
    return totk::IsReadable(note) ? *note : 0;
}
```

`uintptr_t` is a number that is big enough for an address. `reinterpret_cast` says "treat this number as an address". Ugly word, but you see it everywhere in mods.

Then the same way as in the demo:

```cpp top
s32* Hearts(totk::ActorBase* actor) {
    const uintptr_t components = Follow(reinterpret_cast<uintptr_t>(actor) + totk::actor_off::Components);
    const uintptr_t life = components != 0 ? Follow(components + 0x5f * 8) : 0;
    const uintptr_t box = life != 0 ? Follow(life + 0x1830) : 0;
    auto* hearts = reinterpret_cast<s32*>(box + 8);
    return box != 0 && totk::IsReadable(hearts) ? hearts : nullptr;
}
```

Now it's easy. The game counts in **quarter hearts**, so 4 is one full heart. This one gives Link a heart back as soon as he has less than one:

```cpp calc
if (s_Player != nullptr) {
    s32* hearts = Hearts(s_Player);
    if (hearts != nullptr && *hearts > 0 && *hearts < 4) *hearts = 4;
}
```

It works with every actor that has hearts, not only Link.

## Give him a push

Teleporting looks hard. A push looks like a real jump. For this we call a function of the game itself:

```cpp top
void Push(totk::ActorBase* link, const totk::Vec3f& speed) {
    const uintptr_t components = Follow(reinterpret_cast<uintptr_t>(link) + totk::actor_off::Components);
    const uintptr_t player = components != 0 ? Follow(components + 0x75 * 8) : 0;
    if (player == 0) return;
    using SetSpeed = void(uintptr_t player, const totk::Vec3f* speed, u64);
    totk::Resolve<SetSpeed*>(totk::sym::PlayerComp_setLinearVelocity)(player, &speed, 0);
}
```

```cpp top
volatile int s_Push = 0;
```

```cpp input
if ((held & input::ZL) && (pressed & input::Left)) s_Push = 4;
```

```cpp calc
if (s_Push > 0 && s_Player != nullptr) {
    totk::Vec3f pos = totk::ActorPos(s_Player);
    pos.y += 0.5f;
    if (s_Push == 4) game::SetTransform(s_Player, pos, totk::ActorRot(s_Player));
    else Push(s_Player, totk::Vec3f{0, 20, 0});
    s_Push = s_Push - 1;
}
```

A push only works in the air, the ground holds Link. That's why we lift him half a meter first and push during the next three frames.

The three numbers are the speed in x, y and z. Here it's straight up.

## His bones

Link has 127 bones, and they have names. A few you might want:

| Bone | Number |
| `Head` | 59 |
| `Neck` | 58 |
| `Spine_1`, `Spine_2` | 2, 3 |
| `Arm_1_L`, `Arm_1_R` | 5, 32 |
| `Wrist_L`, `Wrist_R` | 10, 37 |
| `Weapon_L`, `Weapon_R` | 29, 56 |
| `Leg_1_L`, `Leg_1_R` | 112, 118 |
| `Ankle_L`, `Ankle_R` | 116, 122 |
| `Ponytail_A_1` | 97 |

How to move them is something for later. The functions are `Unit_getBoneLocal` and `Unit_setBoneLocal` in the {{link offsetlist}}.

# Time and weather

Both belong to one manager, the **WorldManagerModule**. These examples show how you talk to a manager, and it works the same way with the others.

## Get the manager

An address from the list that ends in `sInstance` isn't the manager itself. It's a note with the manager's address. So we follow it. `Follow` is the helper from {{link link}}, here it is again in case you don't have it:

```cpp top
uintptr_t Follow(uintptr_t address) {
    auto* note = reinterpret_cast<uintptr_t*>(address);
    return totk::IsReadable(note) ? *note : 0;
}
```

```cpp top
uintptr_t WorldManager() {
    const uintptr_t world = Follow(totk::Resolve<uintptr_t>(totk::sym::WorldMgr_sInstance));
    return totk::IsReadable(reinterpret_cast<void*>(world), 0x2390) ? world : 0;
}
```

## Make it storm

| Number | Weather |
| 0 | clear |
| 1 | cloudy |
| 2 | rain |
| 3 | heavy rain |
| 6 | thunder |
| 7 | thunder and rain |

```cpp top
void SetWeather(u32 weather) {
    const uintptr_t world = WorldManager();
    if (world != 0) totk::Resolve<void (*)(uintptr_t, u32, u32)>(totk::sym::WorldMgr_setWeather)(world, weather, 1);
}

void ResetWeather() {
    const uintptr_t world = WorldManager();
    if (world != 0) totk::Resolve<void (*)(uintptr_t, u32)>(totk::sym::WorldMgr_resetWeather)(world, 1);
}
```

Hold ZL and press Right to switch it on and off:

```cpp top
volatile bool s_Storm = false;
bool s_WasStorm = false;
```

```cpp input
if ((held & input::ZL) && (pressed & input::Right)) s_Storm = !s_Storm;
```

The game always wants its own weather back, so we ask again in every frame. When the storm is over, we give it back once.

```cpp calc
if (s_Player != nullptr) {
    if (s_Storm) SetWeather(7);
    else if (s_WasStorm) ResetWeather();
    s_WasStorm = s_Storm;
}
```

## Change the time

The clock is a field in the manager, at `0x98`. We don't turn the hands ourselves. We write down which time we want and raise a flag, and the game does the rest.

{{demo clock}}

```cpp top
void SetClock(float hour) {
    const uintptr_t world = WorldManager();
    const uintptr_t clock = world != 0 ? Follow(world + 0x98) : 0;
    if (!totk::IsReadable(reinterpret_cast<void*>(clock), 0x50)) return;
    *reinterpret_cast<float*>(clock + 0x48) = hour * 3600;
    *reinterpret_cast<s32*>(clock + 0x4c) = -1; // same day
    u32& flags = *reinterpret_cast<u32*>(clock + 0x08);
    flags = (flags & ~4u) | 2u;
}
```

```cpp top
volatile bool s_Night = false;
```

```cpp input
if ((held & input::StickL) && (pressed & input::Down)) s_Night = true;
```

```cpp calc
if (s_Night && s_Player != nullptr) SetClock(21);
s_Night = false;
```

> warn: The game loads for a moment after you change the time. So do it when a button is pressed, never in every frame.

`|` and `&` work with single bits. `flags | 2` switches a bit on, `flags & ~4` switches one off. Many yes/no values are packed into one number like this.

#pragma once
// Time, weather, rupees and other values from the save file, and a push for Link.
// Only call these from OnCalc.
#include "totk.hpp"

namespace world {

    enum Weather : u32 { Clear = 0, Cloudy = 1, Rain = 2, HeavyRain = 3, Thunder = 6, ThunderRain = 7 };

    // the game wants its own weather back, so call SetWeather every frame while you need it
    void SetWeather(u32 weather);
    void ResetWeather();

    // hours since midnight, 13.5 is half past one. -1 while nothing is loaded
    float Hour();
    void SetHour(float hour);

    // Values from the save file. They have names like "PlayerStatus.CurrentRupee",
    // open a .sav file in Purah Studio to see them all. A written value arrives a few frames later.
    constexpr u32 Hash(const char* name);
    bool GetInt(u32 hash, s32& out);
    bool SetInt(u32 hash, s32 value);
    bool GetBool(u32 hash, bool& out);
    bool SetBool(u32 hash, bool value);

    // -1 while nothing is loaded
    s32 Rupees();
    void AddRupees(s32 count);

    // Component number of an actor, 0 if it's not there. The numbers are in the documentation.
    uintptr_t Component(totk::ActorBase* actor, int index);

    // Pushes Link, y is up. Only works while he is in the air, so on the ground lift him
    // half a meter with game::SetTransform first and push during the next three frames.
    void Push(totk::ActorBase* link, const totk::Vec3f& speed);

    // murmur3, that's how the game turns names into numbers
    constexpr u32 Hash(const char* name) {
        auto rotate = [](u32 x, int n) { return x << n | x >> (32 - n); };
        auto byte = [&](u32 i) { return static_cast<u32>(static_cast<u8>(name[i])); };
        u32 length = 0;
        while (name[length] != 0) length++;
        u32 h = 0;
        u32 i = 0;
        for (; i + 4 <= length; i += 4) {
            u32 k = byte(i) | byte(i + 1) << 8 | byte(i + 2) << 16 | byte(i + 3) << 24;
            k = rotate(k * 0xcc9e2d51, 15) * 0x1b873593;
            h = rotate(h ^ k, 13) * 5 + 0xe6546b64;
        }
        if (i < length) {
            u32 k = 0;
            for (u32 j = length; j > i; j--) k = k << 8 | byte(j - 1);
            h ^= rotate(k * 0xcc9e2d51, 15) * 0x1b873593;
        }
        h ^= length;
        h = (h ^ h >> 16) * 0x85ebca6b;
        h = (h ^ h >> 13) * 0xc2b2ae35;
        return h ^ h >> 16;
    }
}

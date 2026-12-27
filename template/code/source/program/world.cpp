#include "world.hpp"

namespace world {

    namespace {
        // follows a pointer, 0 if there is nothing to read
        uintptr_t Follow(uintptr_t address) {
            const auto* p = reinterpret_cast<const uintptr_t*>(address);
            return totk::IsReadable(p) ? *p : 0;
        }

        uintptr_t Manager(uintptr_t sym) { return Follow(totk::Resolve<uintptr_t>(sym)); }

        uintptr_t Clock() {
            const uintptr_t world = Manager(totk::sym::WorldMgr_sInstance);
            const uintptr_t clock = world != 0 ? Follow(world + 0x98) : 0;
            return totk::IsReadable(reinterpret_cast<void*>(clock), 0x50) ? clock : 0;
        }

        constexpr u32 RupeeHash = Hash("PlayerStatus.CurrentRupee");
        static_assert(RupeeHash == 0xa77921d7 && Hash("abc") == 0xb3dd93fa);
    }

    void SetWeather(u32 weather) {
        const uintptr_t mgr = Manager(totk::sym::WorldMgr_sInstance);
        if (mgr != 0) totk::Resolve<void (*)(uintptr_t, u32, u32)>(totk::sym::WorldMgr_setWeather)(mgr, weather, 1);
    }

    void ResetWeather() {
        const uintptr_t mgr = Manager(totk::sym::WorldMgr_sInstance);
        if (mgr != 0) totk::Resolve<void (*)(uintptr_t, u32)>(totk::sym::WorldMgr_resetWeather)(mgr, 1);
    }

    float Hour() {
        const uintptr_t clock = Clock();
        return clock != 0 ? *reinterpret_cast<const float*>(clock + 0x28) / 3600 : -1;
    }

    // we only write down which time we want and raise a flag, the game does the rest
    void SetHour(float hour) {
        const uintptr_t clock = Clock();
        if (clock == 0) return;
        *reinterpret_cast<float*>(clock + 0x48) = hour * 3600;
        *reinterpret_cast<s32*>(clock + 0x4c) = -1; // same day
        *reinterpret_cast<u32*>(clock + 0x08) |= 2;
    }

    bool GetInt(u32 hash, s32& out) {
        const uintptr_t mgr = Manager(totk::sym::Gmd_sInstance);
        if (mgr == 0) return false;
        return totk::Resolve<u64 (*)(uintptr_t, s32*, u32)>(totk::sym::Gmd_getInt)(mgr, &out, hash) & 1;
    }

    bool SetInt(u32 hash, s32 value) {
        const uintptr_t mgr = Manager(totk::sym::Gmd_sInstance);
        if (mgr != 0) totk::Resolve<void (*)(uintptr_t, s32, u32)>(totk::sym::Gmd_setInt)(mgr, value, hash);
        return mgr != 0;
    }

    bool GetBool(u32 hash, bool& out) {
        const uintptr_t mgr = Manager(totk::sym::Gmd_sInstance);
        u8 value = 0;
        if (mgr == 0 || !(totk::Resolve<u64 (*)(uintptr_t, u8*, u32)>(totk::sym::Gmd_getBool)(mgr, &value, hash) & 1)) return false;
        out = value != 0;
        return true;
    }

    bool SetBool(u32 hash, bool value) {
        const uintptr_t mgr = Manager(totk::sym::Gmd_sInstance);
        if (mgr != 0) totk::Resolve<void (*)(uintptr_t, u32, u32)>(totk::sym::Gmd_setBool)(mgr, value ? 1 : 0, hash);
        return mgr != 0;
    }

    s32 Rupees() {
        s32 count = 0;
        return GetInt(RupeeHash, count) ? count : -1;
    }

    void AddRupees(s32 count) {
        const s32 now = Rupees();
        if (now < 0) return;
        const s32 sum = now + count;
        SetInt(RupeeHash, sum < 0 ? 0 : sum > 999999 ? 999999 : sum);
    }

    uintptr_t Component(totk::ActorBase* actor, int index) {
        const uintptr_t list = Follow(reinterpret_cast<uintptr_t>(actor) + totk::actor_off::Components);
        return list != 0 ? Follow(list + index * 8) : 0;
    }

    void Push(totk::ActorBase* link, const totk::Vec3f& speed) {
        const uintptr_t player = Component(link, 0x75);
        if (player != 0)
            totk::Resolve<void (*)(uintptr_t, const totk::Vec3f*, u64)>(totk::sym::PlayerComp_setLinearVelocity)(player, &speed, 0);
    }
}

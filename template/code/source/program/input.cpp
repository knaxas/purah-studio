#include "input.hpp"
#include "totk.hpp"

// sead::NinJoyNpadDevice::calc fills 9 slots (8 controllers + handheld) with the last 16 states each.
// They start at device + slot * 0xE98 + 0x58, newest one first.

namespace input {

    namespace {
        struct NpadState {
            s64 samplingNumber;
            u64 buttons;
            s32 lx, ly;
            s32 rx, ry;
            u32 attributes;
            u32 _pad;
        };
        static_assert(sizeof(NpadState) == 0x28);

        constexpr s32 SlotCount = 9;
        constexpr s32 HistoryCount = 16;
        constexpr uintptr_t SlotStride = 0xE98;
        constexpr uintptr_t StatesOffset = 0x58;

        Listener* s_Listener = nullptr;
        bool s_Block = false;
        u64 s_PrevHeld = 0;
        u64 s_Suppress = 0;  // hidden until they're let go

        NpadState* States(void* device, s32 slot) {
            return reinterpret_cast<NpadState*>(reinterpret_cast<uintptr_t>(device) + slot * SlotStride + StatesOffset);
        }

        HOOK_DEFINE_TRAMPOLINE(NpadCalc) {
            static void Callback(void* device) {
                Orig(device);

                u64 held = 0;
                for (s32 s = 0; s < SlotCount; s++) {
                    NpadState& st = States(device, s)[0];
                    if (st.samplingNumber != 0) held |= st.buttons;
                }
                u64 pressed = held & ~s_PrevHeld;
                s_PrevHeld = held;

                bool wasBlocked = s_Block;
                if (s_Listener) s_Listener(held, pressed);
                if (wasBlocked && !s_Block) s_Suppress = held; // menu just closed, don't let the game see that press

                s_Suppress &= held;
                u64 hideMask = s_Block ? ~0ull : s_Suppress;
                if (hideMask == 0) return;

                for (s32 s = 0; s < SlotCount; s++) {
                    NpadState* hist = States(device, s);
                    for (s32 i = 0; i < HistoryCount; i++) {
                        hist[i].buttons &= ~hideMask;
                        if (s_Block) { hist[i].lx = hist[i].ly = hist[i].rx = hist[i].ry = 0; }
                    }
                }
            }
        };
    }

    void SetListener(Listener* listener) { s_Listener = listener; }
    void SetBlockGameInput(bool block) { s_Block = block; }
    void Swallow(u64 mask) { s_Suppress |= mask; }

    void InstallHooks() {
        NpadCalc::InstallAtOffset(totk::sym::NinJoyNpadDevice_calc);
    }
}

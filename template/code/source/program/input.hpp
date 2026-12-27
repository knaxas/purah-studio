#pragma once
// Reads the controller and can hide buttons from the game, like while your own menu is open.
#include "lib.hpp"

namespace input {

    // same bits as nn::hid::NpadButton. StickL and StickR are clicking the sticks in
    enum Button : u64 {
        A = 1ull << 0, B = 1ull << 1, X = 1ull << 2, Y = 1ull << 3,
        StickL = 1ull << 4, StickR = 1ull << 5,
        L = 1ull << 6, R = 1ull << 7, ZL = 1ull << 8, ZR = 1ull << 9,
        Plus = 1ull << 10, Minus = 1ull << 11,
        Left = 1ull << 12, Up = 1ull << 13, Right = 1ull << 14, Down = 1ull << 15,
        LStickLeft = 1ull << 16, LStickUp = 1ull << 17, LStickRight = 1ull << 18, LStickDown = 1ull << 19,
    };

    // held = everything that's down, pressed = what just went down
    using Listener = void (u64 held, u64 pressed);
    void SetListener(Listener* listener);

    // while this is true the game thinks nobody touches the controller
    void SetBlockGameInput(bool block);

    // hides these buttons until they're let go, only call it from the listener
    void Swallow(u64 mask);

    void InstallHooks();
}

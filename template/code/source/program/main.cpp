#include "lib.hpp"
#include "loggers.hpp"
#include "totk.hpp"
#include "game.hpp"
#include "input.hpp"
#include "draw.hpp"
#include "world.hpp"

// Starting point for new mods, for TotK 1.0.0 and 1.2.1.
// Three functions matter: OnCalc, OnInput and OnDraw. The rest just hooks them up.
// Logging.Log(...) ends up in the Ryujinx log.
// As a demo, L3 + R3 toggles a little box with Link's position.

#define TAG "[" EXL_MODULE_NAME "] "

namespace {

    u64 s_Frame = 0;
    totk::ActorBase* s_Player = nullptr;

    // drawing runs on a different thread, so only share simple values with it
    volatile bool s_Overlay = true;
    volatile bool s_HasPlayer = false;
    totk::Vec3f s_PlayerPos{};

    // runs every frame, 30 times a second
    void OnCalc() {
        s_Frame++;

        // Link can be a new actor after a loading screen, so look him up again now and then
        if (s_Frame % 30 == 0 || s_Player == nullptr) {
            totk::ActorBase* player = game::FindResidentActor("Player");
            if (player != s_Player) {
                Logging.Log(TAG "Player actor: %p", player);
                s_Player = player;
            }
        }

        s_HasPlayer = s_Player != nullptr;
        if (s_Player != nullptr) s_PlayerPos = totk::ActorPos(s_Player);

        // TODO: your stuff goes here
    }

    // held = all buttons that are down, pressed = only the ones that just went down
    void OnInput(u64 held, u64 pressed) {
        const u64 combo = input::StickL | input::StickR;
        if ((held & combo) == combo && (pressed & combo) != 0) {
            s_Overlay = !s_Overlay;
            input::Swallow(combo); // or the game reacts to it too
        }
    }

    // the screen is 1280 x 720 here, 0/0 is the top left corner
    void OnDraw(draw::Canvas& c) {
        if (!s_Overlay) return;
        c.Rect(10, 10, 300, 52, totk::Color4f{0, 0, 0, 0.6f});
        c.Text(18, 16, 0.8f, totk::Color4f{1, 1, 1, 1}, EXL_MODULE_NAME " (L3 + R3)");
        if (s_HasPlayer)
            c.Text(18, 38, 0.7f, totk::Color4f{0.7f, 0.9f, 1, 1}, "Link: %.1f %.1f %.1f",
                   s_PlayerPos.x, s_PlayerPos.y, s_PlayerPos.z);
        else
            c.Text(18, 38, 0.7f, totk::Color4f{0.7f, 0.7f, 0.7f, 1}, "no player");
    }

    HOOK_DEFINE_TRAMPOLINE(FrameworkProcCalc) {
        static void Callback(void* self) {
            Orig(self);   // let the game do its frame first
            OnCalc();
        }
    };
}

extern "C" void exl_main(void* x0, void* x1) {
    /* Setup hooking environment. */
    exl::hook::Initialize();

    if (totk::Version() == totk::GameVersion::Unknown) {
        Logging.Log(TAG "this game version is not supported, the mod stays off");
        return;
    }

    FrameworkProcCalc::InstallAtOffset(totk::sym::Framework_procCalc);

    input::SetListener(OnInput);
    input::InstallHooks();

    draw::SetDrawCallback(OnDraw);
    draw::InstallHooks();

    Logging.Log(TAG "module loaded (TotK %s)", totk::Version() == totk::GameVersion::V121 ? "1.2.1" : "1.0.0");
}

extern "C" NORETURN void exl_exception_entry() {
    /* Note: this is only applicable in the context of applets/sysmodules. */
    EXL_ABORT("Default exception handler called!");
}

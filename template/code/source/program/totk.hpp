#pragma once
// Where things are inside the game. Only fits TotK 1.0.0 (build id 082CE09B06E33A12),
// on any other version these numbers are wrong and the game crashes.
// They come from aquacluck/totk-lotuskit (GPL-2.0, syms/exking, TOTK_100) and our own Ghidra project,
// see docs/re-notes.md.
#include "lib.hpp"
#include <cstddef>

namespace totk {

    namespace sym {
        constexpr uintptr_t Framework_procDraw          = 0x00ae20dc; // engine::framework::Framework::procDraw_
        constexpr uintptr_t Framework_procCalc          = 0x009dcda4; // engine::framework::Framework::procCalc_
        constexpr uintptr_t ActorMgr_requestCreateAsync = 0x00a5fdf8; // engine::actor::ActorMgr::requestCreateActorAsync
        constexpr uintptr_t ActorBase_forceSetMatrix    = 0x0069a18c; // engine::actor::ActorBase::forceSetMatrix
        constexpr uintptr_t BaseProc_requestDelete      = 0x00674ddc; // engine::actor::BaseProc::requestDelete(reason) (AI-Node OneShotGenericDeleteThisActor)
        constexpr uintptr_t ActorMgr_sInstance          = 0x046479e0; // data: engine::actor::ActorMgr*
        constexpr uintptr_t SceneModule_sInstance       = 0x04663f08; // data: engine::scene::SceneModule*

        // cutscenes, talking, shrine entrances
        constexpr uintptr_t EventMgr_sInstance          = 0x0464a988; // data: engine::event::EventMgr*
        constexpr uintptr_t EventMgr_isPlayingEvent     = 0x00f202a8; // bool (mgr, bool strict): mgr+0x58 != null

        constexpr uintptr_t NinJoyNpadDevice_calc       = 0x029b442c; // sead::NinJoyNpadDevice::calc

        // for draw.cpp
        constexpr uintptr_t Inline_StealHeap            = 0x008111a8; // instr: x19 = some sead::Heap* while booting
        constexpr uintptr_t Inline_InitDebugDrawersCall = 0x00ea5118; // instr: bl agl::init_debug_drawers, x1 = create arg
        constexpr uintptr_t Inline_DrawLayerDebugCheck  = 0x00857f28; // instr: bics wzr, w9(0x28), w8 ; x21 = agl::lyr::Layer*
        constexpr uintptr_t agl_InitDebugDrawers        = 0x00ea6834; // agl::init_debug_drawers(sead::Heap*, GraphicsModuleCreateArg&)
        constexpr uintptr_t Layer_drawDebugInfo         = 0x00858998; // agl::lyr::Layer::drawDebugInfo_(const RenderInfo&)
        constexpr uintptr_t TextWriter_ctor             = 0x0108ed1c; // sead::TextWriter::TextWriter(DrawContext*, const Viewport*)
        constexpr uintptr_t TextWriter_dtor             = 0x029bc880; // sead::TextWriter::~TextWriter()
        constexpr uintptr_t TextWriter_setupGraphics    = 0x0184c778; // static sead::TextWriter::setupGraphics(DrawContext*)
        constexpr uintptr_t TextWriter_setCursorTopLeft = 0x0108ecd8; // sead::TextWriter::setCursorFromTopLeft(const Vector2f&)
        constexpr uintptr_t TextWriter_printf           = 0x0184c9e0; // sead::TextWriter::printf(const char*, ...)
        constexpr uintptr_t PrimDrawer_begin            = 0x021f74f8; // sead::PrimitiveDrawer::begin()
        constexpr uintptr_t PrimDrawer_end              = 0x021f7520; // sead::PrimitiveDrawer::end()
        constexpr uintptr_t PrimDrawer_drawQuad         = 0x021f7608; // sead::PrimitiveDrawer::drawQuad(const Color4f&, const Color4f&)
        constexpr uintptr_t PrimDrawer_setDrawCtx       = 0x021f74f0; // sead::PrimitiveDrawer::setDrawCtx(DrawContext*)
        constexpr uintptr_t PrimRendererBackend_got     = 0x04566488; // data: pointer to the primitive renderer backend pointer
    }

    template<typename T> inline T Resolve(uintptr_t off) {
        return reinterpret_cast<T>(exl::util::modules::GetTargetOffset(off));
    }

    struct Vec2f { float x, y; };
    struct Vec3f { float x, y, z; };
    struct Color4f { float r, g, b, a; };
    struct Mtx44f { float m[4][4]; };
    struct Mtx33f { float m[3][3]; };       // row major
    struct Mtx34f { float m[3][4]; };       // row major, position is in the last column
    static_assert(sizeof(Vec3f) == 0xC && sizeof(Mtx33f) == 0x24 && sizeof(Mtx34f) == 0x30);

    using SafeString = const char*;           // no vtable in TotK, it's really just the pointer

    // engine::actor::ActorBase, only the parts we need
    namespace actor_off {
        constexpr size_t Name     = 0x210; // sead::SafeString mActorName
        constexpr size_t Position = 0x2AC; // sead::Vector3f   (checked in setPositionAndRotationDirect)
        constexpr size_t Rotation = 0x2B8; // sead::Matrix33f  (checked in setPositionAndRotationDirect)
    }
    struct ActorBase;

    // what you get back from a spawn, the actor itself comes a bit later (layout from lotuskit)
    namespace preactor_off {
        constexpr size_t Actor = 0x60;     // ActorBase* mActor, empty until it's loaded
    }
    struct PreActor;
    inline ActorBase* PreActorActor(PreActor* pa) { return *reinterpret_cast<ActorBase**>(reinterpret_cast<u8*>(pa) + preactor_off::Actor); }

    inline const char* ActorName(ActorBase* a)  { return *reinterpret_cast<const char**>(reinterpret_cast<u8*>(a) + actor_off::Name); }
    inline Vec3f&  ActorPos(ActorBase* a)       { return *reinterpret_cast<Vec3f*>(reinterpret_cast<u8*>(a) + actor_off::Position); }
    inline Mtx33f& ActorRot(ActorBase* a)       { return *reinterpret_cast<Mtx33f*>(reinterpret_cast<u8*>(a) + actor_off::Rotation); }

    // engine::actor::BaseProcMgr::CreateArg
    struct CreateArg {
        Vec3f position{0, 0, 0};
        Mtx33f rotation{{{1, 0, 0}, {0, 1, 0}, {0, 0, 1}}};
        Vec3f scale{1, 1, 1};
        SafeString _40 = "";
        u8 _48 = 0;
        u8 _49[7] = {};
        bool _50 = false;
        u8 _51 = 0, _52 = 0, _53 = 0;
        void* blackboard_info = nullptr;  // bb::InitInfo<32>*
        void* _60 = nullptr;
        ActorBase* parent = nullptr;
        ActorBase* dependent = nullptr;
        ActorBase* creator = nullptr;
        void* creator_rtti = nullptr;
        void* instance_heap = nullptr;
        u8 transform_flags = 0;           // 1 = position, 2 = rotation, 4 = scale
    };
    static_assert(sizeof(CreateArg) == 0x98);
    static_assert(offsetof(CreateArg, blackboard_info) == 0x58);
    static_assert(offsetof(CreateArg, transform_flags) == 0x90);

    // bb::InitInfo<32>, an empty parameter list
    struct BBInitInfo32 {
        s32 size = 32;
        void* params;              // points into its own buffer, so never copy this struct
        s32 param_count = 0;
        u8 buffer[32][0xC8] = {};
        constexpr BBInitInfo32() : params(buffer) {} // constexpr so globals don't need any setup at runtime
        BBInitInfo32(const BBInitInfo32&) = delete;
        BBInitInfo32& operator=(const BBInitInfo32&) = delete;
        void Reset() { size = 32; params = buffer; param_count = 0; }
    };
    static_assert(sizeof(BBInitInfo32) == 0x1918);

    enum class CreatePriority : u32 { Highest, High, Middle, Low, Lowest };

    // teleports an actor, flag is pretty much always 0
    using ForceSetMatrixFn = void (ActorBase* actor, const Mtx34f& mtx, u32 flag);

    using RequestDeleteFn = bool (ActorBase* actor, u32 reason);

    inline Mtx34f MakeMtx34(const Mtx33f& r, const Vec3f& t) {
        return Mtx34f{{{r.m[0][0], r.m[0][1], r.m[0][2], t.x},
                       {r.m[1][0], r.m[1][1], r.m[1][2], t.y},
                       {r.m[2][0], r.m[2][1], r.m[2][2], t.z}}};
    }

    using RequestCreateActorAsyncFn = bool (void* actorMgr, const SafeString& name, const CreateArg& arg,
                                            void* createWatcherRef, CreatePriority prio, void* preActor,
                                            void* actorFile, void* function, bool unk, u32* result, void** outPreActor);

    // Check this before you follow a pointer from the game. Reading a bad one crashes everything.
    inline bool IsReadable(const void* addr, size_t size = 8) {
        if (addr == nullptr) return false;
        MemoryInfo info{};
        u32 page = 0;
        if (R_FAILED(svcQueryMemory(&info, &page, reinterpret_cast<u64>(addr)))) return false;
        if (info.type == 0 || (info.perm & Perm_R) == 0) return false;
        return reinterpret_cast<u64>(addr) + size <= info.addr + info.size;
    }
}

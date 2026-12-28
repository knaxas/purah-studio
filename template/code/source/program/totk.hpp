#pragma once
// Where things are inside the game, for TotK 1.0.0, 1.1.0, 1.1.1, 1.2.0 and 1.2.1.
// The mod finds out by itself which one is running.
// On any other version these numbers are wrong, so there the mod stays off (see exl_main).
// They come from aquacluck/totk-lotuskit (GPL-2.0, syms/exking) and our own Ghidra project,
// see docs/re-notes.md.
#include "lib.hpp"
#include <cstddef>

namespace totk {

    enum class GameVersion : u8 { Unknown, V100, V110, V111, V120, V121 };

    // every version has a different amount of code, that's enough to tell them apart
    inline GameVersion FindVersion() {
        const uintptr_t size = exl::util::GetMainModuleInfo().m_Text.m_Size;
        if (size >= 0x2aa6a10 && size <= 0x2aa7000) return GameVersion::V100;
        if (size >= 0x2b1fcb0 && size <= 0x2b20000) return GameVersion::V110;
        if (size >= 0x2b28050 && size <= 0x2b29000) return GameVersion::V111;
        if (size >= 0x2b0aa40 && size <= 0x2b0b000) return GameVersion::V120;
        if (size >= 0x2b19a50 && size <= 0x2b1a000) return GameVersion::V121;
        return GameVersion::Unknown;
    }

    inline constinit GameVersion s_Version = GameVersion::Unknown;

    inline GameVersion Version() {
        if (s_Version == GameVersion::Unknown) s_Version = FindVersion();
        return s_Version;
    }

    inline const char* VersionName() {
        constexpr const char* Names[] = {"unknown", "1.0.0", "1.1.0", "1.1.1", "1.2.0", "1.2.1"};
        return Names[static_cast<u8>(Version())];
    }

    // One number per version. Use it like a normal number, it picks the right one.
    // It always wants all five, so you can't forget a version.
    struct ByVersion {
        uintptr_t at[5];
        constexpr ByVersion(uintptr_t v100, uintptr_t v110, uintptr_t v111, uintptr_t v120, uintptr_t v121)
            : at{v100, v110, v111, v120, v121} {}
        operator uintptr_t() const {
            const auto version = static_cast<u8>(Version());
            return at[version == 0 ? 0 : version - 1];
        }
    };
    #define TOTK_FIVE_VERSIONS

    namespace sym {
        constexpr ByVersion Framework_procDraw          {0x00ae20dc, 0x00b710b4, 0x00b4f498, 0x00a704e4, 0x00b592a4}; // engine::framework::Framework::procDraw_
        constexpr ByVersion Framework_procCalc          {0x009dcda4, 0x00a39e64, 0x0092b948, 0x0093e450, 0x009d1d2c}; // engine::framework::Framework::procCalc_
        constexpr ByVersion ActorMgr_requestCreateAsync {0x00a5fdf8, 0x00bde0ac, 0x00bc6b08, 0x00b6574c, 0x00ab92cc}; // engine::actor::ActorMgr::requestCreateActorAsync
        constexpr ByVersion ActorBase_forceSetMatrix    {0x0069a18c, 0x0070e204, 0x009e20d0, 0x006b3cd0, 0x006ba86c}; // engine::actor::ActorBase::forceSetMatrix
        constexpr ByVersion BaseProc_requestDelete      {0x00674ddc, 0x007e0a74, 0x00731548, 0x007f9da8, 0x0083aa68}; // engine::actor::BaseProc::requestDelete(reason) (AI-Node OneShotGenericDeleteThisActor)
        constexpr ByVersion ActorMgr_sInstance          {0x046479e0, 0x04725040, 0x0472cf60, 0x047138a0, 0x04722920}; // data: engine::actor::ActorMgr*
        constexpr ByVersion SceneModule_sInstance       {0x04663f08, 0x0472ac58, 0x04732b78, 0x047194b8, 0x04728538}; // data: engine::scene::SceneModule*

        // cutscenes, talking, shrine entrances
        constexpr ByVersion EventMgr_sInstance          {0x0464a988, 0x04727fe8, 0x0472ff08, 0x04716848, 0x047258c8}; // data: engine::event::EventMgr*
        constexpr ByVersion EventMgr_isPlayingEvent     {0x00f202a8, 0x00f3851c, 0x00f35f0c, 0x00f2d4a8, 0x00f14cdc}; // bool (mgr, bool strict): mgr+0x58 != null

        constexpr ByVersion NinJoyNpadDevice_calc       {0x029b442c, 0x02a2c49c, 0x02a341dc, 0x02a1744c, 0x02a267bc}; // sead::NinJoyNpadDevice::calc

        // for world.cpp and the Easy Mode
        constexpr ByVersion WorldMgr_sInstance          {0x045f4ba8, 0x046d06f8, 0x046d8628, 0x046bef00, 0x046cdf78}; // data: WorldManagerModule*
        constexpr ByVersion WorldMgr_setWeather         {0x01da88a4, 0x01e18f38, 0x01e16008, 0x01e01780, 0x01e0d604}; // (mgr, u32 weather, u32 now)
        constexpr ByVersion WorldMgr_resetWeather       {0x01da89b4, 0x01e19048, 0x01e16118, 0x01e01890, 0x01e0d714}; // (mgr, u32 now)
        constexpr ByVersion Gmd_sInstance               {0x04646c60, 0x047242b8, 0x0472c1d8, 0x04712b18, 0x04721b98}; // data: engine::gmd::GameDataMgr*
        constexpr ByVersion Gmd_getBool                 {0x01189d4c, 0x011b08b8, 0x011bc344, 0x011998b8, 0x011a87bc}; // bool (mgr, u8* out, u32 hash)
        constexpr ByVersion Gmd_setBool                 {0x00a02aec, 0x00ab7f84, 0x00adc2c4, 0x00aa2428, 0x00b20a48}; // (mgr, bool, u32 hash)
        constexpr ByVersion Gmd_getInt                  {0x01057a08, 0x00f4f588, 0x00f7918c, 0x00f53028, 0x00f39b90}; // bool (mgr, s32* out, u32 hash)
        constexpr ByVersion Gmd_setInt                  {0x00b90968, 0x00b7ce98, 0x00bdb038, 0x00b20318, 0x00b51b08}; // (mgr, s32, u32 hash)
        constexpr ByVersion PauseMgr_sInstance          {0x04664058, 0x0472ada8, 0x04732cc8, 0x04719608, 0x04728688}; // data: PauseMgr*
        constexpr ByVersion PlayerComp_setLinearVelocity {0x015ebbfc, 0x0163066c, 0x0163523c, 0x01613b3c, 0x01621cbc}; // (player component, const Vec3f& speed, u64 0)

        // for draw.cpp
        constexpr ByVersion Inline_StealHeap            {0x008111a8, 0x0083c2fc, 0x00713b74, 0x007a3428, 0x007f61d0}; // instr: x19 = some sead::Heap* while booting
        constexpr ByVersion Inline_InitDebugDrawersCall {0x00ea5118, 0x00adb7cc, 0x00b03db8, 0x00ab0150, 0x00a9123c}; // instr: bl agl::init_debug_drawers, x1 = create arg
        constexpr ByVersion Inline_DrawLayerDebugCheck  {0x00857f28, 0x0083f5b8, 0x00784e90, 0x007d1fb0, 0x00818340}; // instr: bics wzr, w9(0x28), w8 ; x21 = agl::lyr::Layer*
        constexpr ByVersion agl_InitDebugDrawers        {0x00ea6834, 0x00adceec, 0x00b054d8, 0x00ab1870, 0x00a92964}; // agl::init_debug_drawers(sead::Heap*, GraphicsModuleCreateArg&)
        constexpr ByVersion Layer_drawDebugInfo         {0x00858998, 0x0084002c, 0x007859e0, 0x007d2ae4, 0x0081911c}; // agl::lyr::Layer::drawDebugInfo_(const RenderInfo&)
        constexpr ByVersion TextWriter_ctor             {0x0108ed1c, 0x010bfdf8, 0x010c85b8, 0x010ab4d8, 0x010ad510}; // sead::TextWriter::TextWriter(DrawContext*, const Viewport*)
        constexpr ByVersion TextWriter_dtor             {0x029bc880, 0x02a34730, 0x02a3c480, 0x02a1f700, 0x02a2ea50}; // sead::TextWriter::~TextWriter()
        constexpr ByVersion TextWriter_setupGraphics    {0x0184c778, 0x0189917c, 0x01898d9c, 0x0187a8d4, 0x01888e6c}; // static sead::TextWriter::setupGraphics(DrawContext*)
        constexpr ByVersion TextWriter_setCursorTopLeft {0x0108ecd8, 0x010bfdb4, 0x010c8574, 0x010ab494, 0x010ad4cc}; // sead::TextWriter::setCursorFromTopLeft(const Vector2f&)
        constexpr ByVersion TextWriter_printf           {0x0184c9e0, 0x018993e4, 0x01899004, 0x0187ab3c, 0x018890d4}; // sead::TextWriter::printf(const char*, ...)
        constexpr ByVersion PrimDrawer_begin            {0x021f74f8, 0x022787f8, 0x0227b7e8, 0x02266968, 0x022707c8}; // sead::PrimitiveDrawer::begin()
        constexpr ByVersion PrimDrawer_end              {0x021f7520, 0x02278820, 0x0227b810, 0x02266990, 0x022707f0}; // sead::PrimitiveDrawer::end()
        constexpr ByVersion PrimDrawer_drawQuad         {0x021f7608, 0x02278908, 0x0227b8f8, 0x02266a78, 0x022708d8}; // sead::PrimitiveDrawer::drawQuad(const Color4f&, const Color4f&)
        constexpr ByVersion PrimDrawer_setDrawCtx       {0x021f74f0, 0x022787f0, 0x0227b7e0, 0x02266960, 0x022707c0}; // sead::PrimitiveDrawer::setDrawCtx(DrawContext*)
        constexpr ByVersion PrimRendererBackend_got     {0x04566488, 0x0463f620, 0x04647538, 0x0462dd18, 0x0463cd48}; // data: pointer to the primitive renderer backend pointer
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
        constexpr ByVersion Name      {0x210, 0x218, 0x218, 0x218, 0x218}; // sead::SafeString mActorName
        constexpr ByVersion Components{0x220, 0x228, 0x228, 0x228, 0x228}; // pointer to the list of components
        constexpr ByVersion Position  {0x2AC, 0x2B4, 0x2B4, 0x2B4, 0x2B4}; // sead::Vector3f   (checked in setPositionAndRotationDirect)
        constexpr ByVersion Rotation  {0x2B8, 0x2C0, 0x2C0, 0x2C0, 0x2C0}; // sead::Matrix33f  (checked in setPositionAndRotationDirect)
    }
    struct ActorBase;

    // what you get back from a spawn, the actor itself comes a bit later (layout from lotuskit)
    namespace preactor_off {
        constexpr ByVersion Actor{0x60, 0x20, 0x20, 0x20, 0x20}; // ActorBase* mActor, empty until it's loaded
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

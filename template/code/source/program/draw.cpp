#include "draw.hpp"
#include "loggers.hpp"
#include <cstdarg>
#include <cstdio>
#include <cstring>

// The game crashes while booting if we wake up the debug font and these files are missing.
// So without them everything here stays off and the rest of the mod works like normal.
#if __has_include("../../../romfs/Lib/sead/nvn_font/nvn_font.ntx") \
    && __has_include("../../../romfs/Lib/sead/nvn_font/nvn_font_jis1_mipmap.xtx") \
    && __has_include("../../../romfs/Lib/sead/nvn_font/nvn_font_jis1_tbl.bin") \
    && __has_include("../../../romfs/Lib/sead/nvn_font/nvn_font_shader.bin") \
    && __has_include("../../../romfs/Lib/sead/nvn_font/nvn_font_shader_jis1_mipmap.bin") \
    && __has_include("../../../romfs/Lib/sead/primitive_renderer/primitive_drawer_nvn_shader.bin")
constexpr bool HasTextFiles = true;
#else
constexpr bool HasTextFiles = false;
#endif

// The trick is from aquacluck/totk-lotuskit (GPL-2.0), offsets checked again on every version in totk.hpp.
// Grab a heap while the game boots and use it to set up the debug font and renderer a second time.
// Then push every layer into the debug path, so drawDebugInfo_ gets called for it.
// We replace that one and draw our own stuff on the "Tool 2D" layer.

namespace draw {

    namespace {
        // offsets are from Ghidra, more in docs/re-notes.md
        constexpr size_t Layer_RenderFlags = 0x88;   // u16, bit 13 = draw debug info
        constexpr size_t Layer_NamePtr     = 0xE0;   // FixedSafeString<256>: const char* mStringTop
        constexpr size_t RenderInfo_Viewport = 0x48; // sead::Viewport*
        constexpr size_t RenderInfo_DrawCtx  = 0x58; // agl::DrawContext* (== sead::DrawContext*)

        constexpr size_t TextWriter_Size  = 0x80;
        constexpr size_t TextWriter_Scale = 0x30;    // Vector2f mScale
        constexpr size_t TextWriter_Color = 0x38;    // Color4f  mColor

        using TextWriterCtorFn    = void (void* self, void* drawCtx, void* viewport);
        using TextWriterDtorFn    = void (void* self);
        using SetupGraphicsFn     = void (void* drawCtx);
        using SetCursorTopLeftFn  = void (void* self, const totk::Vec2f& pos);
        using TextWriterPrintfFn  = void (void* self, const char* fmt, ...);
        using InitDebugDrawersFn  = void (void* heap, void* createArg);
        using PrimBeginEndFn      = void (void* drawer);
        using PrimDrawQuadFn      = void (void* drawer, const totk::Color4f& c0, const totk::Color4f& c1);
        using PrimSetDrawCtxFn    = void (void* drawer, void* drawCtx);

        // sead::PrimitiveDrawer has more in it, but drawing a quad only touches these
        struct PrimitiveDrawer {
            void* _0 = nullptr;
            const totk::Mtx34f* model = nullptr;
            const totk::Mtx34f* camera = nullptr;
            const totk::Mtx44f* projection = nullptr;
            void* drawCtx = nullptr;
        };
        static_assert(sizeof(PrimitiveDrawer) == 0x28);

        // turns 1280x720 into the -1..1 the GPU wants, y is flipped
        constinit totk::Mtx44f s_Ortho = {{
            {2.0f / 1280.0f, 0, 0, -1.0f},
            {0, -2.0f / 720.0f, 0, 1.0f},
            {0, 0, 0, 0.5f},
            {0, 0, 0, 1.0f},
        }};
        constinit totk::Mtx34f s_Identity = {{{1, 0, 0, 0}, {0, 1, 0, 0}, {0, 0, 1, 0}}};

        void* s_StolenHeap = nullptr;
        DrawCallback* s_DrawCallback = nullptr;
        s32 s_LoggedLayers = 0;

        template<typename T> T Fn(uintptr_t off) { return totk::Resolve<T>(off); }

        bool PrimitiveBackendReady() {
            auto got = totk::Resolve<void**>(totk::sym::PrimRendererBackend_got);
            if (!totk::IsReadable(got)) return false;
            void** backendPtr = static_cast<void**>(*got);
            return totk::IsReadable(backendPtr) && *backendPtr != nullptr;
        }

        HOOK_DEFINE_INLINE(StealHeap) {
            static void Callback(exl::hook::InlineCtx* ctx) {
                const int heap = totk::Version() == totk::GameVersion::V100 ? 19 : 22;
                if (s_StolenHeap == nullptr) {
                    s_StolenHeap = reinterpret_cast<void*>(ctx->X[heap]);
                    Logging.Log("[" EXL_MODULE_NAME "] draw: heap %p", s_StolenHeap);
                }
            }
        };

        HOOK_DEFINE_INLINE(InitDebugDrawers) {
            // agl's GraphicsModuleCreateArg, the game only reads these two values
            struct CreateArg {
                u8 _0[0xb4c];
                s32 value0;
                u8 _b50[0x10];
                s32 value1;
            };
            static_assert(sizeof(CreateArg) == 0xb64);
            static inline constinit CreateArg s_Arg{};

            static void Callback(exl::hook::InlineCtx* ctx) {
                if (s_StolenHeap == nullptr) {
                    Logging.Log("[" EXL_MODULE_NAME "] draw: no heap, debug drawers not initialized");
                    return;
                }
                auto* gameArg = reinterpret_cast<CreateArg*>(ctx->X[1]);
                s_Arg.value0 = gameArg->value0;
                s_Arg.value1 = gameArg->value1;
                Fn<InitDebugDrawersFn*>(totk::sym::agl_InitDebugDrawers)(s_StolenHeap, &s_Arg);
                Logging.Log("[" EXL_MODULE_NAME "] draw: debug drawers initialized");
            }
        };

        HOOK_DEFINE_INLINE(DrawLayerDebugCheck) {
            static void Callback(exl::hook::InlineCtx* ctx) {
                ctx->W[8] = 0x28; // makes every layer take the debug branch
                auto layer = reinterpret_cast<u8*>(ctx->X[21]);
                *reinterpret_cast<u16*>(layer + Layer_RenderFlags) |= (1 << 13);
            }
        };

        HOOK_DEFINE_TRAMPOLINE(LayerDrawDebugInfo) {
            static void Callback(void* layer, void* renderInfo) {
                // no Orig on purpose, or the game's own debug text shows up
                const char* name = *reinterpret_cast<const char**>(reinterpret_cast<u8*>(layer) + Layer_NamePtr);
                if (!totk::IsReadable(name, 8)) return;

                if (s_LoggedLayers < 24) {
                    s_LoggedLayers++;
                    Logging.Log("[" EXL_MODULE_NAME "] draw: layer '%s'", name);
                }
                if (std::strncmp(name, "Tool 2D", 8) != 0 || s_DrawCallback == nullptr) return;

                auto info = reinterpret_cast<u8*>(renderInfo);
                void* drawCtx = *reinterpret_cast<void**>(info + RenderInfo_DrawCtx);
                void* viewport = *reinterpret_cast<void**>(info + RenderInfo_Viewport);
                if (drawCtx == nullptr || viewport == nullptr) return;

                Fn<SetupGraphicsFn*>(totk::sym::TextWriter_setupGraphics)(drawCtx);

                alignas(16) u8 writer[TextWriter_Size + 0x40] = {};
                Fn<TextWriterCtorFn*>(totk::sym::TextWriter_ctor)(writer, drawCtx, viewport);

                Canvas canvas;
                canvas.textWriter = writer;
                canvas.drawCtx = drawCtx;
                canvas.canDrawRects = PrimitiveBackendReady();
                s_DrawCallback(canvas);

                Fn<TextWriterDtorFn*>(totk::sym::TextWriter_dtor)(writer);
            }
        };
    }

    void Canvas::Rect(float x, float y, float w, float h, const totk::Color4f& color) {
        if (!canDrawRects || w <= 0 || h <= 0) return;

        // the quad is 1x1 around its center, so scale it and move it to the middle of the box
        totk::Mtx34f model = {{{w, 0, 0, x + w * 0.5f}, {0, h, 0, y + h * 0.5f}, {0, 0, 1, 0}}};
        PrimitiveDrawer drawer;
        drawer.model = &model;
        drawer.camera = &s_Identity;
        drawer.projection = &s_Ortho;
        Fn<PrimSetDrawCtxFn*>(totk::sym::PrimDrawer_setDrawCtx)(&drawer, drawCtx);

        Fn<PrimBeginEndFn*>(totk::sym::PrimDrawer_begin)(&drawer);
        Fn<PrimDrawQuadFn*>(totk::sym::PrimDrawer_drawQuad)(&drawer, color, color);
        // draw it mirrored too, one of the two might get culled because y is flipped
        model.m[1][1] = -h;
        Fn<PrimDrawQuadFn*>(totk::sym::PrimDrawer_drawQuad)(&drawer, color, color);
        Fn<PrimBeginEndFn*>(totk::sym::PrimDrawer_end)(&drawer);

        // text after a box looks broken without this
        Fn<SetupGraphicsFn*>(totk::sym::TextWriter_setupGraphics)(drawCtx);
    }

    void Canvas::Text(float x, float y, float scale, const totk::Color4f& color, const char* fmt, ...) {
        if (textWriter == nullptr) return;
        char buf[256];
        va_list args;
        va_start(args, fmt);
        std::vsnprintf(buf, sizeof(buf), fmt, args);
        va_end(args);

        auto w = reinterpret_cast<u8*>(textWriter);
        auto& wScale = *reinterpret_cast<totk::Vec2f*>(w + TextWriter_Scale);
        auto& wColor = *reinterpret_cast<totk::Color4f*>(w + TextWriter_Color);
        auto setCursor = Fn<SetCursorTopLeftFn*>(totk::sym::TextWriter_setCursorTopLeft);
        auto print = Fn<TextWriterPrintfFn*>(totk::sym::TextWriter_printf);

        // 0.8 is what lotuskit uses, easy to read
        wScale = {0.8f * scale, 0.8f * scale};

        wColor = {0, 0, 0, color.a * 0.85f};
        setCursor(textWriter, totk::Vec2f{x + 1.5f, y + 1.5f});
        print(textWriter, "%s", buf);

        wColor = color;
        setCursor(textWriter, totk::Vec2f{x, y});
        print(textWriter, "%s", buf);
    }

    void SetDrawCallback(DrawCallback* cb) { s_DrawCallback = cb; }

    void InstallHooks() {
        if (!HasTextFiles) {
            Logging.Log("[" EXL_MODULE_NAME "] draw: no text files in romfs/Lib/sead, OnDraw stays off");
            return;
        }
        StealHeap::InstallAtOffset(totk::sym::Inline_StealHeap);
        InitDebugDrawers::InstallAtOffset(totk::sym::Inline_InitDebugDrawersCall);
        DrawLayerDebugCheck::InstallAtOffset(totk::sym::Inline_DrawLayerDebugCheck);
        LayerDrawDebugInfo::InstallAtOffset(totk::sym::Layer_drawDebugInfo);
    }
}

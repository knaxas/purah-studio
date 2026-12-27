#pragma once
// Text and boxes on top of the game. Uses the debug drawing that's still in there, just switched off.
// Coordinates are always 1280x720 from the top left, no matter the real resolution.
#include "totk.hpp"

namespace draw {

    class Canvas {
    public:
        void Rect(float x, float y, float w, float h, const totk::Color4f& color);
        // x/y is the top left corner of the text, scale 1.0 is normal size
        void Text(float x, float y, float scale, const totk::Color4f& color, const char* fmt, ...)
            __attribute__((format(printf, 6, 7)));

        // set by draw.cpp, leave these alone
        void* textWriter = nullptr;
        bool canDrawRects = false;
        void* drawCtx = nullptr;
    };

    // called once per frame, on the render thread
    using DrawCallback = void (Canvas& canvas);
    void SetDrawCallback(DrawCallback* cb);

    // has to be called from exl_main, later is too late
    void InstallHooks();
}

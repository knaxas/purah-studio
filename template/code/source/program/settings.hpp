#pragma once
// Numbers that are still there after a restart, for example what the player chose in your menu.
// They end up as a text file on the SD card (in emulators in the folder "sdcard"):
// PurahMods/<your mod's name>.txt

namespace settings {

    // fallback is used until something was saved under this name
    float Get(const char* key, float fallback);

    // Writes the file right away, so only call it when something changed and not every frame.
    // false if there is no SD card or too many names (more than 32, or longer than 31 letters)
    bool Set(const char* key, float value);
}

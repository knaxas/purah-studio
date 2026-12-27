#include "settings.hpp"
#include "lib.hpp"
#include "loggers.hpp"
#include "setting.hpp"
#include <nn/fs.hpp>
#include <cstdio>
#include <cstdlib>
#include <cstring>

// exlaunch has no headers for these, the game brings them along
namespace nn::fs {
    Result CreateDirectory(const char* path);
    Result GetEntryType(DirectoryEntryType* type, const char* path);
    Result SetFileSize(FileHandle handle, s64 size);
}

namespace settings {

    namespace {
        struct Entry {
            char key[32];
            float value;
        };
        constexpr int Most = 32;

        // Two mods can't use the same name for the SD card, so everyone gets their own.
        char s_Card[16];
        char s_Folder[32];
        char s_File[256];

        constinit Entry s_Entries[Most] = {};
        int s_Count = 0;
        bool s_Tried = false;
        bool s_Mounted = false;
        char s_Text[Most * 64];

        bool Exists(const char* path) {
            nn::fs::DirectoryEntryType type;
            return R_SUCCEEDED(nn::fs::GetEntryType(&type, path));
        }

        Entry* Find(const char* key) {
            for (int i = 0; i < s_Count; i++)
                if (std::strcmp(s_Entries[i].key, key) == 0) return &s_Entries[i];
            return nullptr;
        }

        bool Put(const char* key, float value) {
            Entry* entry = Find(key);
            if (entry == nullptr) {
                const size_t length = std::strlen(key);
                if (s_Count == Most || length == 0 || length >= sizeof(Entry::key)) return false;
                entry = &s_Entries[s_Count++];
                std::memcpy(entry->key, key, length + 1);
            }
            entry->value = value;
            return true;
        }

        void Load() {
            if (s_Tried) return;
            s_Tried = true;
            u32 number = 0;
            for (const char* c = EXL_MODULE_NAME; *c != 0; c++) number = number * 31 + static_cast<u8>(*c);
            std::snprintf(s_Card, sizeof(s_Card), "sd%08x", number);
            std::snprintf(s_Folder, sizeof(s_Folder), "%s:/PurahMods", s_Card);
            std::snprintf(s_File, sizeof(s_File), "%s/%s.txt", s_Folder, EXL_MODULE_NAME);
            const Result rc = nn::fs::MountSdCardForDebug(s_Card);
            s_Mounted = R_SUCCEEDED(rc);
            nn::fs::FileHandle file;
            if (!s_Mounted || !Exists(s_File) || R_FAILED(nn::fs::OpenFile(&file, s_File, nn::fs::OpenMode_Read))) {
                Logging.Log("[" EXL_MODULE_NAME "] settings: nothing saved yet (sd card 0x%x)", rc);
                return;
            }
            long size = 0;
            nn::fs::GetFileSize(&size, file);
            const long most = sizeof(s_Text) - 1;
            if (size > most) size = most;
            const bool ok = size > 0 && R_SUCCEEDED(nn::fs::ReadFile(file, 0, s_Text, size));
            nn::fs::CloseFile(file);
            s_Text[ok ? size : 0] = 0;

            for (char* line = s_Text; line != nullptr && *line != 0;) {
                char* next = std::strchr(line, '\n');
                if (next != nullptr) *next++ = 0;
                char* equals = std::strchr(line, '=');
                if (equals != nullptr) {
                    *equals = 0;
                    Put(line, std::strtof(equals + 1, nullptr));
                }
                line = next;
            }
        }

        bool Save() {
            if (!s_Mounted) return false;
            size_t length = 0;
            for (int i = 0; i < s_Count; i++) {
                const int n = std::snprintf(s_Text + length, sizeof(s_Text) - length, "%s=%g\n", s_Entries[i].key, s_Entries[i].value);
                if (n < 0 || length + n >= sizeof(s_Text)) return false;
                length += n;
            }
            if (!Exists(s_Folder)) nn::fs::CreateDirectory(s_Folder);
            if (!Exists(s_File) && R_FAILED(nn::fs::CreateFile(s_File, 0))) return false;
            nn::fs::FileHandle file;
            if (R_FAILED(nn::fs::OpenFile(&file, s_File, nn::fs::OpenMode_Write | nn::fs::OpenMode_Append))) return false;
            nn::fs::SetFileSize(file, length);
            const auto flush = nn::fs::WriteOption::CreateOption(nn::fs::WriteOptionFlag_Flush);
            const Result rc = nn::fs::WriteFile(file, 0, s_Text, length, flush);
            nn::fs::CloseFile(file);
            return R_SUCCEEDED(rc);
        }
    }

    float Get(const char* key, float fallback) {
        Load();
        const Entry* entry = Find(key);
        return entry != nullptr ? entry->value : fallback;
    }

    bool Set(const char* key, float value) {
        Load();
        return Put(key, value) && Save();
    }
}

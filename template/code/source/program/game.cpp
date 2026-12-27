#include "game.hpp"
#include "loggers.hpp"
#include <cstring>

namespace game {

    namespace {
        template<typename T> T Read(uintptr_t addr) { return *reinterpret_cast<T*>(addr); }
        bool Readable(uintptr_t addr, size_t size = 8) { return totk::IsReadable(reinterpret_cast<void*>(addr), size); }

        // Needed for spawning. 6 KB, too big for the stack.
        // Don't make this a static inside a function, the game freezes then.
        constinit totk::BBInitInfo32 s_InitInfo;
    }

    // SceneModule -> scene -> component 13 is the ResidentActorMgr, which has a list of links to actors.
    // Path is from totk-lotuskit (util/actor.cpp). While loading any of these can be garbage,
    // that's why every step gets checked.
    totk::ActorBase* FindResidentActor(const char* wantedName) {
        auto smPtr = totk::Resolve<uintptr_t>(totk::sym::SceneModule_sInstance);
        if (!Readable(smPtr)) return nullptr;
        uintptr_t sm = Read<uintptr_t>(smPtr);
        if (!Readable(sm + 0x1e8)) return nullptr;
        uintptr_t scene = Read<uintptr_t>(sm + 0x1e8);
        if (!Readable(scene + 0x58)) return nullptr;
        uintptr_t compList = Read<uintptr_t>(scene + 0x58);
        if (!Readable(compList + 13 * 8)) return nullptr;
        uintptr_t residentMgr = Read<uintptr_t>(compList + 13 * 8);
        if (!Readable(residentMgr + 0x20, 0x10)) return nullptr;

        s32 count = Read<s32>(residentMgr + 0x20);
        uintptr_t links = Read<uintptr_t>(residentMgr + 0x28);
        if (count <= 0 || count > 64 || !Readable(links, count * 0x70)) return nullptr;

        for (s32 i = 0; i < count; i++) {
            uintptr_t linkData = Read<uintptr_t>(links + i * 0x70 + 0x8);
            if (!Readable(linkData + 0x40)) continue;
            auto actor = Read<totk::ActorBase*>(linkData + 0x40);
            if (!Readable(reinterpret_cast<uintptr_t>(actor) + totk::actor_off::Name)) continue;
            const char* name = totk::ActorName(actor);
            if (!totk::IsReadable(name, 1)) continue;
            if (std::strcmp(name, wantedName) == 0) return actor;
        }
        return nullptr;
    }

    totk::PreActor* RequestSpawn(const char* actorName, const totk::Vec3f& pos, const totk::Mtx33f& rot) {
        totk::CreateArg arg;
        arg.position = pos;
        arg.rotation = rot;
        arg.transform_flags = 1 | 2 | 4;
        s_InitInfo.Reset();
        arg.blackboard_info = &s_InitInfo;

        auto create = totk::Resolve<totk::RequestCreateActorAsyncFn*>(totk::sym::ActorMgr_requestCreateAsync);
        void* actorMgr = *totk::Resolve<void**>(totk::sym::ActorMgr_sInstance);
        totk::SafeString name = actorName;
        u32 result = 0xFFFFFFFF;
        void* preActor = nullptr;
        bool ok = create(actorMgr, name, arg, nullptr, totk::CreatePriority::High, nullptr, nullptr, nullptr,
                         false, &result, &preActor);

        Logging.Log("[" EXL_MODULE_NAME "] spawn %s at (%.2f, %.2f, %.2f) -> ok=%d result=%u preActor=%p",
                    actorName, pos.x, pos.y, pos.z, ok ? 1 : 0, result, preActor);
        return ok ? static_cast<totk::PreActor*>(preActor) : nullptr;
    }

    totk::ActorBase* ResolveSpawned(totk::PreActor* preActor, const char* expectedName) {
        if (preActor == nullptr) return nullptr;
        uintptr_t pa = reinterpret_cast<uintptr_t>(preActor);
        if (!Readable(pa + totk::preactor_off::Actor)) return nullptr;
        totk::ActorBase* actor = totk::PreActorActor(preActor);
        if (actor == nullptr) return nullptr;
        if (!Readable(reinterpret_cast<uintptr_t>(actor) + totk::actor_off::Name)) return nullptr;
        const char* name = totk::ActorName(actor);
        if (!totk::IsReadable(name, 1) || std::strcmp(name, expectedName) != 0) return nullptr;
        return actor;
    }

    bool IsEventPlaying() {
        auto mgrPtr = totk::Resolve<uintptr_t>(totk::sym::EventMgr_sInstance);
        if (!Readable(mgrPtr)) return false;
        void* mgr = Read<void*>(mgrPtr);
        if (mgr == nullptr) return false;
        return totk::Resolve<bool (*)(void*, bool)>(totk::sym::EventMgr_isPlayingEvent)(mgr, false);
    }

    bool Delete(totk::ActorBase* actor) {
        auto requestDelete = totk::Resolve<totk::RequestDeleteFn*>(totk::sym::BaseProc_requestDelete);
        bool ok = requestDelete(actor, 0);
        Logging.Log("[" EXL_MODULE_NAME "] delete %p -> %d", actor, ok ? 1 : 0);
        return ok;
    }

    void SetTransform(totk::ActorBase* actor, const totk::Vec3f& pos, const totk::Mtx33f& rot) {
        auto forceSetMatrix = totk::Resolve<totk::ForceSetMatrixFn*>(totk::sym::ActorBase_forceSetMatrix);
        forceSetMatrix(actor, totk::MakeMtx34(rot, pos), 0);
    }
}

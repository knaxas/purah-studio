#pragma once
// The useful stuff: find, spawn, move and delete actors.
#include "totk.hpp"

namespace game {

    // only finds actors that are always loaded, like "Player" or "PlayerCamera". nullptr if it's not there
    totk::ActorBase* FindResidentActor(const char* name);

    // The actor shows up a few frames later. If you need it, keep the PreActor and
    // ask ResolveSpawned until you get something.
    totk::PreActor* RequestSpawn(const char* actorName, const totk::Vec3f& pos, const totk::Mtx33f& rot);

    // nullptr while it's still loading, or if it's already gone again
    totk::ActorBase* ResolveSpawned(totk::PreActor* preActor, const char* expectedName);

    // true during cutscenes, when talking to someone or entering a shrine
    bool IsEventPlaying();

    // gone after a frame or two
    bool Delete(totk::ActorBase* actor);

    // teleports it
    void SetTransform(totk::ActorBase* actor, const totk::Vec3f& pos, const totk::Mtx33f& rot);
}

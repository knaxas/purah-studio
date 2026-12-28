# Reverse-engineering notes (TotK 1.0.0 to 1.2.1)

Everything below is 1.0.0 unless it says something else.

## What is different in later versions
| Version | Build id | Size of the code |
|---|---|---|
| 1.0.0 | `082CE09B06E33A123CB1E2770F5F9147709033DB` | `0x2aa6a10` |
| 1.1.0 | `D5AD6AC71EF53E3E52417C1B81DBC9B4142AA3B3` | `0x2b1fcb0` |
| 1.1.1 | `168DD518D925C7A327677286E72FEDA833314919` | `0x2b28050` |
| 1.2.0 | `6F32C68DD3BC7D77AA714B80E92A096A737CDA77` | `0x2b0aa40` |
| 1.2.1 | `9B4E43650501A4D4489B4BBFDB740F26AF3CF850` | `0x2b19a50` |

The addresses are different in every version, all of them are in `totk.hpp`. They were found by matching
the code from 1.0.0 and from 1.2.1, both ways gave the same numbers. Everything in `world.hpp`, `game.hpp`,
`input.hpp` and `draw.hpp` was tried in the game on all five versions.

The rest changed once, in 1.1.0, and stayed like that until 1.2.1:
- `BaseProc` is 8 bytes bigger, so everything in `ActorBase` from the name on moves by 8
  (name 0x218, components 0x228, position 0x2B4, rotation 0x2C0).
- `PreActor` has its actor at 0x20 instead of 0x60.
- Player component 0x75: the stamina part starts at 0x1388 instead of 0x1358.
- `Inline_StealHeap`: the heap is in x22 instead of x19.
- The life component 0x5f, the list of the pause manager, the clock and the camera are the same.
- Pushing Link (`PlayerComp_setLinearVelocity`) only works while he is in the air, in every version.

Main NSO build id `082CE09B06E33A123CB1E2770F5F9147709033DB`. All addresses are module offsets.
Image base in Ghidra is 0.

## Sources
- [aquacluck/totk-lotuskit](https://github.com/aquacluck/totk-lotuskit) (GPL-2.0): symbol table
  `syms/exking/**` (TOTK_100 column) and struct layouts `src/program/structs/*`.
- Checked again in Ghidra.

## Finding things
- AI node `getName` functions return the node name; their vtables are found through the
  `R_AARCH64_RELATIVE` relocations (Ghidra did not create references
  to these strings).

## Symbols used
| Offset | Symbol | Verified |
|---|---|---|
| `0x00ae20dc` | `engine::framework::Framework::procDraw_` | function entry (`b +4` stub) |
| `0x009dcda4` | `engine::framework::Framework::procCalc_` | function entry |
| `0x00a5fdf8` | `engine::actor::ActorMgr::requestCreateActorAsync` | function entry |
| `0x0069a18c` | `engine::actor::ActorBase::forceSetMatrix` | decompiled |
| `0x007f13c0` | `engine::actor::ActorBase::setPositionAndRotationDirect` | decompiled |
| `0x00674ddc` | `engine::actor::BaseProc::requestDelete(proc, reason)` (from `OneShotGenericDeleteThisActor`) | decompiled |
| `0x046479e0` | `engine::actor::ActorMgr::sInstance` (data) | from lotuskit |
| `0x04663f08` | `engine::scene::SceneModule::sInstance` (data) | from lotuskit |

## Layouts
- TotK's `sead::SafeString` has **no vtable**: it is a plain `const char*` (8 bytes).
- `ActorBase` (1.0.0): `mActorName` 0x210, `mComponents` (PtrArray) 0x218 (`mPtrs` at 0x220),
  `mPosition` **0x2AC**, `mRotation` (Matrix33f, row major) **0x2B8**, `mScale` 0x2DC.
  `setPositionAndRotationDirect` writes 0x2AC..0x2D8; `forceSetMatrix` writes the next transform
  at 0x2E8 (pos) / 0x2F4.. (rot).
- `BaseProcMgr::CreateArg` is 0x98 bytes, `bb::InitInfo<32>` is 0x1918 bytes.
- Resident actor lookup (Player, PlayerCamera, ...): `SceneModule -> +0x1e8 scene -> +0x58 components ->
  [13] ResidentActorMgr`, `+0x20 count`, `+0x28 links` (stride 0x70), `link+0x8 -> linkData`, `linkData+0x40 -> actor`.

## Input
- `sead::NinJoyNpadDevice::calc` `0x029b442c`: per npad id (9 slots, stride `0xE98`) the last
  16 `nn::hid` states at `+0x58` (state[0] newest, 0x28 bytes each: sampling, buttons, sticks, attr).

## Debug drawing (approach from lotuskit, checked on 1.0.0)
| Offset | What | Verified |
|---|---|---|
| `0x008111a8` | inline: `x19` = sead::Heap* during boot | from lotuskit |
| `0x00ea5118` | inline: `bl agl::init_debug_drawers` (`0x00ea6834`), `x1` = create arg | disassembly |
| `0x00857f28` | inline: `bics wzr, w9(=0x28), w8`; `x21` = Layer | disassembly |
| `0x00858998` | `agl::lyr::Layer::drawDebugInfo_(layer, RenderInfo&)` | decompiled |
- Layer: `mRenderFlags` u16 at 0x88 (bit 13), name `const char*` at 0xE0 (FixedSafeString<256>).
- RenderInfo: viewport 0x48, draw context 0x58 (drawDebugInfo_ itself builds a TextWriter from these).
- sead::TextWriter: 0x80 bytes, ctor `0x0108ed1c`, dtor `0x029bc880`, setupGraphics `0x0184c778`,
  setCursorFromTopLeft `0x0108ecd8`, printf `0x0184c9e0`; mScale 0x30, mColor 0x38.
- sead::PrimitiveDrawer: `+0x08` model Mtx34*, `+0x10` camera Mtx34*, `+0x18` projection Mtx44*,
  `+0x20` DrawContext*; begin `0x021f74f8`, end `0x021f7520`, drawQuad(c0,c1) `0x021f7608`
  (unit quad), backend via GOT `0x04566488`. `0x021f7540` is the game's own 2D rect helper.
- `agl::init_debug_drawers` loads `Lib/sead/primitive_renderer/primitive_drawer_nvn_shader.bin` and
  `Lib/sead/nvn_font/{nvn_font_shader.bin, nvn_font.ntx, nvn_font_shader_jis1_mipmap.bin,
  nvn_font_jis1_mipmap.xtx, nvn_font_jis1_tbl.bin}`. Retail TotK romfs does **not** contain them;
  a missing file = null deref (crash at boot, PC 0x214d16c). They go into `romfs/Lib/sead`.
  `draw.cpp` checks for them while building and stays off if one is missing.

## Events / pause
- `engine::event::EventMgr::sInstance` `0x0464a988` (lotuskit). `0x00f202a8(mgr, bool strict)` = event playing:
  `mgr+0x58 != null` (strict additionally asks the current event). Many systems return early on it (e.g. `0x01bd8880`).
- `engine::module::PauseMgr` (`*0x04664058`): requestPause `0x01092294` / releasePause `0x00f56800` (by request hash,
  entries 0x20 bytes: `+8` hash, `+0xc..+0x18` 128-bit target mask, `+0x1c` counter); query "target paused" `0x008d3980(hash)`.

## Pitfalls
- No function-local `static` with a non-trivial init: it needs `__cxa_guard`, which hangs here.
  Use namespace-scope `constinit` globals (`-fno-threadsafe-statics` is set in `code/config.mk`).

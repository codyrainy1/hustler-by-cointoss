# Hustler by CoinToss

A modified build of **Hustler d137** (made by **CoinTosser**), repackaged and extended by **CoinToss**.

This repository contains source code and build tools. The **Releases** page has a complete, ready-to-run package for each CPU type (Zen 5, Zen 4, Zen 3 and AVX2), with every runtime file needed to play **and the full source code inside the same ZIP**. You still need your own copy of the Xbox Series build 1.0.2.1 game files.

## What is added in this build

- **DLSS** support with F10 / `settings.ini` options for Upscaler, Upscaler mode (Native / DLAA, Ultra Quality, Quality, Balanced, Performance, Ultra Performance), and DLSS preset (A–O, default E).
- **DLSS Ray Reconstruction** (`ray_reconstruction = on` in `settings.ini` or F10 → Picture → Ray Reconstruction). Uses `nvngx_dlssd.dll` (included in `bin/dlss/`) with guides built from the engine's surfaces, camera and traced reflections. Works with the DLSS upscaler; set it before launching so the title's reflection spatial filter is turned off at startup.
- **Steady indirect light** (Beer's steady temporal GI resolve, ported from VODKA via Darner / Volteone's GI Experimental release): keeps indirect light in dark places and glossy light on far ceilings from flickering while the view rests. On by default; F10 -> Picture -> **Steady indirect light** (`steady_light`, from the next start) turns it off and runs the pack's own resolve. `LARP_STEADY_LIGHT=0` sets the startup default to off.
- **DualSense support ported from Beer 0.15.2** with its own F10 page and `[dualsense]` settings: haptics and gain, adaptive triggers and strength (0-100%), trigger rumble (Vibrate / Wall / Off), Adaptive Speed Limiter, lightbar, touchpad gestures, touchpad map pan/pinch (one finger pans the map, two pinch), controller speaker and gain, radio calls through the speaker, and PS5 fine shake (engine/road haptics and pad shake). No effect on other controllers.
- **Kept-texture VRAM floor (from Visix Hustler)**: on a nearly full card up to 384 MiB of textures nobody is showing stay on the GPU while 256 MiB of the card remains free, instead of being dropped and read again (on 8 GB cards none stayed before). Automatic on every card when memory gets tight; `LARP_KEPT_FLOOR_MB` changes the floor (default 384, 0 turns it off).
- **Weather and rain fixes** ported from Visix/Larp (on by default in F10 -> Picture as **Rain fix** and **Weather fix**): rainy weathers that bring clouds without drops get the game's own rain (the sky and drops follow the rain), and weather a mission left locked is released while the season moves on with the story. Rain fix (`rain_fix`) applies live; Weather fix (`weather_fix`) places its hooks at startup. `LARP_RAIN_FIX=0` / `LARP_WEATHER_FIX=0` turn them off.
- **Hair shadows in the sun** (from LarpSandwich Native / Larp More Better): hair with the sun behind it is shaded as it should be instead of glowing through. On by default; F10 -> Picture -> **Hair shadows in the sun** (`hair_tile_shadows`, applies at the next start) turns it off, `LARP_HAIR_TILE_SHADOWS=0` changes the startup default.
- **Performance work ported from Tequila, LarpSandwich Native and J-BOX**: jobs of 1.5 ms and more may go ahead of the frame's turn and 64 KiB pieces are copied only once their threads are done; the async mapper has a fast single-region path with atomic request/reuse and the GPU writer tracks written buffer parts (fewer copies); a drawn-pipeline history feeds the ahead compiler; short waits skip the timer (from Tequila). SysDependency workers sleep on user-space futex words with exact wake and linked recheck, the job queue and the engine's lock give way while they spin, and three engine hot spots do the same work in fewer cycles (from Tequila 0.7.2 via LarpSandwich Native); J-BOX's idle-before-poll patch is placed first. Root signatures are memoized during pipeline preparation, textures are kept longer on the card (30 s) with a resource-size query cache, and loading screens/main menu are held to 60 FPS (`LARP_LOADING_FPS`) so the loading threads get the processor (from J-BOX / Tequila 0.7.2). Also thread priority above normal for file and mapper workers.
- **Allow tearing** toggle in F10 → Picture (`allow_tearing`), applied live. On by default; when the display supports DXGI tearing, presents may tear instead of waiting for the screen's refresh. Off makes every present wait for the refresh.
- **Frame-rate cap** choices 20 / 30 / 40 / 50 / 60 / 75 / 90 / 120 / 144 / 165 / 240 / unlimited in F10 → Picture (`frame_rate`). The F9 numbers page shows the current cap and `[` / `]` change it without opening F10.
- **Skodar FrameGen** backend (`Frame generator = dlss` or `skodar`) using Streamline's proxy swap chain and device queue for DLSS frame generation.
- **Frame generation** 2x / 3x / 4x (RTX 30 cards need the MFG Unlocker `winmm.dll`).
- **NVIDIA Reflex** Off / On / Boost.
- **HDR** option (requires Windows HDR to be enabled for the display).
- **Resolution** selector in F10 (requires a restart).
- **F10 settings menu** for all of the above (Picture page and DualSense page). Upscaler mode, DLSS preset, Frame generation, NVIDIA Reflex, Allow tearing, Ray Reconstruction and all DualSense options apply live; Upscaler on/off, Frame generator, Steady indirect light, HDR and Resolution take effect at the next start.
- `COMPILE-ALL.cmd` helper to precompile known pipelines into the user cache.
- `FIX-STUTTER.cmd` one-click stutter fix (see below).
- `NO-LOW-ADDRESSES-FIX.cmd` one-click fix for the `no low addresses` / `16 MiB of low addresses are too few` startup error (see below).

Pipeline/shader caches, logs and saves stay outside the game folder.

## Stutter fix (pipeline loading)

The frame freezes while new shader pipelines were being built have been fixed by:

- **Precompiling all known pipelines** into the user cache with `COMPILE-ALL.cmd` (about 110,000 pipelines). Hustler also prepares pipelines before play on first start, so gameplay does not wait on pipeline compilation.
- **Keeping Windows Developer Mode off** so the normal DirectX shader cache (`D3DSCache`) fast path stays enabled.
- **Keeping the finished/ready pipeline cache files** in `%LOCALAPPDATA%\Hustler\cache\pipelines\pc` instead of the source folder.

### Automatic stutter fix: `FIX-STUTTER.cmd`

Close the game and run **`FIX-STUTTER.cmd`** once (it asks for Administrator permission). It automatically:

1. Turns Windows **Developer Mode OFF**.
2. Moves the old `finished-*.bin` / `ready-*.bin` pipeline cache files into `%LOCALAPPDATA%\Hustler\cache\pipelines\moved-stutterfix-<date>` (so nothing is lost).
3. Rebuilds all known graphics pipelines on every CPU thread (this can take several minutes; up to about 15 minutes the first time). Do not close the window while it runs.
4. Checks the log to confirm the Windows shader cache is on.

When it finishes, start the game with `START.cmd`. Run `FIX-STUTTER.cmd` again after a GPU driver update, or if the game starts stuttering.

Do not delete `%LOCALAPPDATA%\Hustler\cache` or `%LOCALAPPDATA%\D3DSCache`. After a GPU driver update, or if you rename/move `bin\hustler.exe`, the cache key changes: run `FIX-STUTTER.cmd` (or `COMPILE-ALL.cmd`) once again so the cache is rebuilt before play.

## "No low addresses" startup error

If the game closes at startup with **`the game cannot start: no low addresses are to be had`** or **`16 MiB of low addresses are too few`**, Windows Bottom-up ASLR was turned off for `hustler.exe` (for example by an old `Set-ProcessMitigation -Disable ... BottomUp` command). Windows then packs `render.pack` and the NVIDIA driver allocations into the low 2 GiB that Hustler needs.

Close the game and run **`NO-LOW-ADDRESSES-FIX.cmd`** once (it asks for Administrator permission). It turns **BottomUp** and **HighEntropy** ASLR back ON for `hustler.exe` and checks the result. It can be run from the package folder or downloaded standalone and run from anywhere. Then run `START.cmd`. If the error still appears, restart Windows and run the fix once more.

Manual command (Administrator PowerShell):

```powershell
Set-ProcessMitigation -Name hustler.exe -Enable BottomUp,HighEntropy
Get-ProcessMitigation -Name hustler.exe | Select-Object -ExpandProperty Aslr
```

`BottomUp` and `HighEntropy` must both show `ON`.

## Which download should I pick?

The current build (December 26, 2026, with Ray Reconstruction, the full DualSense page, weather and rain fixes, hair shadows, the kept-texture VRAM floor, Allow tearing, the frame-rate cap and the Tequila / LarpSandwich / J-BOX performance ports) is the ZIP for your CPU. Each ZIP is a **complete package** — download it, extract it, and run `SETUP.cmd` once. Setup asks for your game folder, builds `bin\hustler.exe` from your own game copy, saves `game-dir.txt`, then starts the game. No separate DLL download or renaming is needed.

| Current package | CPU | Notes |
| --- | --- | --- |
| `hustler-by-cointoss-zen5.zip` | AMD Zen 5 — Ryzen 9000 series desktop, Ryzen AI 300 series mobile, EPYC Turin | `hustler_game.dll` compiled with `-C target-cpu=znver5`. Fastest choice for Zen 5 only. |
| `hustler-by-cointoss-zen4.zip` | AMD Zen 4 — Ryzen 7000 series desktop and mobile, EPYC Genoa | `hustler_game.dll` compiled with `-C target-cpu=znver4`. Best choice for Ryzen 7000 (e.g. 7600, 7700X, 7800X3D, 7900X, 7950X3D). |
| `hustler-by-cointoss-zen3.zip` | AMD Zen 3 — Ryzen 5000 series desktop and mobile (e.g. 5600, 5800X3D, 5950X), EPYC Milan | `hustler_game.dll` compiled with `-C target-cpu=znver3`. Best choice for Ryzen 5000. |
| `hustler-by-cointoss-avx2.zip` | Intel Haswell (4th gen Core) and newer, AMD Zen 1–2 (Ryzen 1000–3000), or any CPU with AVX2 | `hustler_game.dll` compiled for `x86-64-v3` (AVX2, FMA, BMI1/2). **Pick this one if you are unsure.** |

All four ZIPs on the release are the current December 26, 2026 build; the older December 24 packages were replaced in place.

**Do not use the Zen 5, Zen 4 or Zen 3 package on an older CPU** — its `hustler_game.dll` uses instructions older CPUs do not have and will crash. CPUs without AVX2 are not supported by these builds.

The Zen 5 / Zen 4 / Zen 3 / AVX2 choice only changes CPU code generation in `hustler_game.dll`; gameplay features are identical.

Each ZIP contains everything needed to run **plus the full source tree**: `bin\hustler.exe`, `bin\hustler_builder.exe`, the matching `bin\hustler_game.dll`, `bin\render.pack`, `bin\render.pipelines`, `bin\D3D12\D3D12Core.dll`, `bin\streamline\` and `bin\dlss\` (Streamline/DLSS DLLs, including `nvngx_dlssd.dll` for Ray Reconstruction), `bin\winmm.dll` (MFG Unlocker), `SETUP.cmd`, `START.cmd`, `MAKE.cmd`, `COMPILE-ALL.cmd`, `FIX-STUTTER.cmd`, `NO-LOW-ADDRESSES-FIX.cmd`, `README.md`, `LICENSE`, `Cargo.toml`, `Cargo.lock`, `apps/`, `crates/`, `docs/`, `third-party/`, `tools/` and build config files.

## Setup

1. Download and extract the ZIP for your CPU.
2. Run `SETUP.cmd` and enter the folder containing your own `game_scarlett_master.exe` (the Xbox Series build 1.0.2.1 game dump). Setup writes `game-dir.txt`, builds `bin\hustler.exe` from your game copy, then starts the game.
3. On first start Hustler prepares shader pipelines (the console window says so) — this can take several minutes. For a faster start run `FIX-STUTTER.cmd` once first: it turns Developer Mode off, clears the old cache state and precompiles all known pipelines into your user cache.
4. If the game shows `no low addresses are to be had` or `16 MiB of low addresses are too few`, run `NO-LOW-ADDRESSES-FIX.cmd` once and start again.

If you prefer the manual steps: run `MAKE.cmd` once, then `START.cmd`.

### F10 settings

Open F10 in game. The menu has pages for **Picture**, **DualSense**, **The engine's own**, and **Keys and mouse**. Picture also has **Steady indirect light** (on by default, applies at the next start).

- **Picture**: HDR, Resolution, Upscaler, Upscaler mode, DLSS preset, Ray Reconstruction, Frame generation, Frame generator, NVIDIA Reflex, Frame-rate cap, Rain fix, Weather fix, Hair shadows in the sun, Allow tearing, and the other picture options. Upscaler mode, DLSS preset, Frame generation, NVIDIA Reflex, Ray Reconstruction, Rain fix, Allow tearing and Frame-rate cap apply live; Upscaler on/off, Frame generator, Weather fix, HDR and Resolution take effect at the **next start**. Ray Reconstruction turns off the title's reflection spatial filter only at startup, so enable it before launching for full effect.
- **DualSense**: haptics and gain, adaptive triggers and trigger strength, trigger rumble, speed limiter, lightbar, touchpad gestures, touchpad map (one-finger pan / two-finger pinch on the map, on by default), speaker and speaker gain, radio calls, and PS5 fine shake. All apply live.
- **F9** cycles the numbers overlay; on its "everything" page the frame-rate cap is shown and `[` / `]` step it.

Settings are stored in `%LOCALAPPDATA%\Hustler\data\7952987A\settings.ini` (DualSense options are in the `[dualsense]` section). The older `LARP_*` environment variables still work as startup defaults.

## Build from source

Requirements: Rust 1.98.1 (pinned by `rust-toolchain.toml`) and Visual Studio C++ build tools.

The release profile already uses `opt-level = 3`, Fat LTO and `codegen-units = 1`. The DLLs in the release packages are also PGO-optimized (`-C profile-use`): an instrumented build was trained on three gameplay runs (startup, Hustler menu, on-foot movement and camera, F9/F10 overlays) on a Ryzen 9 7900X with an RTX 3080, and the merged profile was applied to all four CPU variants. Build with:

```bat
cargo build --release --locked -p hustler-game
```

This produces `target\release\hustler_game.dll` and `target\release\hustler.exe` (renamed to `hustler_builder.exe` for the `bin\` folder).

CPU-specific builds:

```bat
set RUSTFLAGS=-C target-cpu=znver5
cargo build --release --locked -p hustler-game

set RUSTFLAGS=-C target-cpu=znver4
cargo build --release --locked -p hustler-game

set RUSTFLAGS=-C target-cpu=znver3
cargo build --release --locked -p hustler-game

set RUSTFLAGS=-C target-cpu=x86-64-v3
cargo build --release --locked -p hustler-game
```

## Repository layout

| Path | What it is |
| --- | --- |
| `apps/game` | `hustler_game.dll` and the `hustler_builder` tool (`hustler.exe` in Cargo) |
| `crates/hustler-*` | PC renderer, input, sound and settings code |
| `crates/larp-*` | Lower-level libraries used by Hustler |
| `docs/` | Technical notes (`PC_RENDER.md`, `PC_SYSTEM.md`) |
| `bin/` | `hustler_builder.exe` and the default AVX2 `hustler_game.dll` (full runtime files are in the release ZIPs) |
| `SETUP.cmd` | One-step setup: asks for your game folder, builds `bin\hustler.exe`, starts the game |
| `MAKE.cmd` | Builds `bin\hustler.exe` from your own game copy |
| `START.cmd` | Starts the game |
| `COMPILE-ALL.cmd` | Precompiles all known shader pipelines |
| `FIX-STUTTER.cmd` | One-click stutter fix: Developer Mode off, old cache moved aside, all pipelines rebuilt |
| `NO-LOW-ADDRESSES-FIX.cmd` | One-click fix for the `no low addresses` / `16 MiB of low addresses are too few` startup error |

## Credits and licence

- **Hustler** — made by **CoinTosser**; this is a modified copy of version d137. All credit for Hustler goes to CoinTosser.
- Additional DLSS / HDR / Reflex / frame generation / F10 / Skodar work and this repackaging — **CoinToss**.
- **DualSense** support adapts **Beer 0.15.2**; **Ray Reconstruction** guides adapt **Darner**'s native Hustler port (GPL-3.0-or-later); **Steady indirect light** adapts Beer's steady GI resolve via **VODKA** and **Darner / Volteone's GI Experimental release** (GPL-3.0-or-later).
- **Performance ports** adapt **Tequila** (Ememas07), **LarpSandwich Native** (MochaMishu, after Tequila 0.7.2 and Larp More Better) and **J-BOX** (j-group9013850); **Hair shadows in the sun** is from LarpSandwich Native / Larp More Better (GPL-3.0-or-later).
- Hustler builds on the work of upstream compatibility-layer projects and their contributors; source-file notices are kept for their authors.
- Licence: **GPL-3.0-or-later**, see `LICENSE`.

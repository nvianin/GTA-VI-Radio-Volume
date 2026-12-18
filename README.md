# GTA VI Radio Wheel Volume Control

Lightweight, **zero-detour** standalone `.asi` plugin for **GTA VI** (Xbox Series build `1.0.2.1` under VODKA / Larp / ViceHook) that lets you adjust your vehicle & **Earbuds** radio volume on the fly — right from the native Radio Wheel — without touching game master/dialogue/SFX volume.

## Features

- **Vehicles & Earbuds Linear Emitter Gain** — drives `audVehicleRadioEmitter + 0x3B8` (bound to `g_PlayerVehicle`) and `audEarbudsRadioEmitter + 0x3B8` (when wearing Earbuds on foot), leaving world/portable radios and dialogue untouched.
- **Native GTA VI `CUiPrompt` on the Radio Wheel** — displays `Radio Volume: 100%` (bound to `Y`) in GTA VI's native horizontal bottom-row HUD (`0x022D_D400`) only while `hud_quick_select` (`0x2C79_0E9C` in `CUiHudManager 0x0999_ABD8`) is actually open (never firing during radio-locked missions), using `type_mask |= 1 << 18` in `CPromptSystem::CheckPromptRejection`.
- **Zero Code Detours** — no `.text` patches, compatible with every other radio/HUD mod.

## Controls

- **Gamepad**: Hold `D-Pad Left` (Radio Wheel) + press `Y` → cycles `Mute → 25% → 50% → 75% → 100% → Mute`
- **Keyboard**: `Ctrl + PageUp` (+10%), `Ctrl + PageDown` (-10%), `Ctrl + M` (Mute toggle)

## Build

```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
cp target/x86_64-pc-windows-gnu/release/gta_vi_radio_volume.dll gta_vi_radio_volume.asi
```

Drop `gta_vi_radio_volume.asi` into your runtime's `mods/` folder.

## License

MIT

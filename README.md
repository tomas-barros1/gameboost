# GameBoost

**Give your game priority without closing your browser, launchers, or other apps.**

GameBoost is a lightweight Windows tray app that detects when you start a game and lowers the scheduling priority of selected background apps. They can still use spare CPU time; they just have lower priority when your game needs it. No installer, no window to keep open.

[**Download GameBoost for Windows x64**](https://github.com/tomas-barros1/gameboost/releases/latest) · [Report an issue or request a game](https://github.com/tomas-barros1/gameboost/issues/new)

## Get started

1. Download and run `gameboost.exe` from the latest release. The ZIP contains the same executable plus the README and sample config.
2. Launch a supported game. GameBoost waits briefly before making changes so a short-lived launcher process doesn't trigger game mode.
3. Right-click the GameBoost tray icon to check its status, pause or resume monitoring, open the config or log, or quit. The tray menu and status are available in English and Portuguese. GameBoost uses Portuguese when your system language is Portuguese and English otherwise.

GameBoost undoes its session changes on a normal game exit, pause, or quit. You can run it as a regular user; Windows may prevent it from adjusting apps running as administrator.

## What it changes

- **Background apps:** Lowers CPU scheduling priority for selected apps such as Chrome, Steam, and Battle.net. It also applies EcoQoS and lowers memory priority by default. Apps that undo this on their own (Chrome restores the visible tab's renderer to Normal) are re-lowered on the next check, roughly every 3 seconds while a game is running.
- **Power:** Switches to **High Performance** by default, or to a custom Windows power plan if configured. Turn this off if you prefer to keep your current plan, especially on a laptop running on battery.
- **Wi-Fi:** Requests media streaming mode and disables background scans on wireless adapters during play. This can help if Wi-Fi scans cause latency spikes; it doesn't affect Ethernet.
- **Your game:** Leaves the game's own priority alone by default. Set `boost_game = true` to use `Above Normal` instead.

GameBoost doesn't cap background CPU usage or guarantee higher FPS. It's most useful when background apps and your game are competing for CPU time.

## Supported games

Built-in detection includes CS2, VALORANT, Fortnite, Overwatch, League of Legends, Dota 2, Diablo IV, PUBG, Rocket League, Elden Ring, Cyberpunk 2077, and more. See the [full executable list](default_config.toml).

Don't see your game? Right-click the tray icon, choose **Add game…**, and select the game's `.exe`. GameBoost adds it to the detection list without requiring a restart. If you're not sure which executable to choose, check **Task Manager → Details** while the game is running.

You can also choose **Open config.toml** in the tray menu and edit the existing `extra_games` line:

```toml
extra_games = ["mygame.exe"]
```

Use the game's executable, not its launcher. Changes are picked up automatically. To add a background app, use `extra_background` the same way.

## Settings and startup

The editable config is `%APPDATA%\gameboost\config.toml`. See [`default_config.toml`](default_config.toml) for all defaults. A few useful settings:

| Setting | Default | What it controls |
| --- | --- | --- |
| `high_performance_plan` | `true` | Switch power plans during gameplay. Set to `false` to keep the current plan. |
| `power_plan_guid` | Unset | Optional GUID of an installed plan to use instead of High Performance. Run `powercfg /list` to find it. |
| `wifi_media_mode` | `true` | Enable Wi-Fi media streaming mode and disable background scans during gameplay. |
| `eco_qos` / `low_memory_priority` | `true` | Apply EcoQoS and lower memory priority for selected background apps. |
| `background_priority` | `"idle"` | Use `"below_normal"` for a less aggressive priority change. |
| `boost_game` | `false` | Raise the game's priority to `Above Normal`. |
| `min_game_secs` / `exit_grace_secs` | `5` / `6` | Wait before applying changes or undoing them, to avoid reacting to brief launches or restarts. |
| `games` / `background` | Built-in lists | Replace the default executable lists. Use `extra_games` / `extra_background` to extend them instead. |

To start GameBoost when you sign in, keep the executable in a permanent folder, then right-click the tray icon and select **Start with Windows** (**Iniciar com o Windows** in Portuguese). Select it again to remove the startup entry. You can also use `--install` or `--uninstall` from PowerShell. To leave your current power plan alone for one run, launch with `--no-adjust-power-profile`. Run `.\gameboost.exe --help` to list all options (the output follows your Windows display language).

For a custom gaming plan, set `high_performance_plan = true` and add `power_plan_guid = "YOUR-PLAN-GUID"` to `config.toml`. Keep your usual plan active before launching a game. GameBoost switches to the custom plan on game detection and restores the previous one when the session ends, unless you manually switched plans in the meantime.

For troubleshooting, choose **Open log** in the tray menu or open `%LOCALAPPDATA%\gameboost\gameboost.log`. If GameBoost is force-closed during a game, it attempts to restore the power plan and re-enable Wi-Fi background scans on its next launch. Process priority changes aren't recovered after a forced exit.

## Inspired by GameBoostHD

GameBoost is a Rust reimplementation of [r1ch's GameBoostHD](https://r1ch.net/projects/gameboosthd). The original introduced the approach this project builds on: lower the priority of background apps when a game starts, switch the power plan, and reduce Wi-Fi scanning during play. This version adds tray controls, editable game and app lists, startup registration, and recovery for power and Wi-Fi settings after a forced exit.

Two differences from GameBoostHD 1.43: GameBoost adjusts Wi-Fi at the adapter level but doesn't implement the original's `SetSocketMediaStreamingMode` call. Also, the original advertises both 32-bit and 64-bit Windows support; this project currently publishes only Windows x64 builds.

## Verify a download

GitHub Actions builds each release and publishes `SHA256SUMS.txt` with checksums for both the executable and the ZIP. In PowerShell, run the command below and compare the hash with the `gameboost.exe` entry in `SHA256SUMS.txt`:

```powershell
Get-FileHash .\gameboost.exe -Algorithm SHA256
```

In Git Bash or WSL, put the downloaded files in the same folder and run `sha256sum -c SHA256SUMS.txt --ignore-missing`.

## Build from source

On Windows with the Rust stable MSVC toolchain:

```powershell
cargo test --locked
cargo build --release --locked
```

The executable is written to `target\release\gameboost.exe`.

<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Webcam: Frame and style a live camera for video calls"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Webcam</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Webcam/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Webcam/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Webcam/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Webcam/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#start-a-preview">Start a preview</a> &middot; <a href="#shortcuts">Shortcuts</a> &middot; <a href="#privacy">Privacy</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Webcam/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Webcam turns a Windows camera into a live, adjustable video feed. Frame a shot, change the background, save a look and take full-size PNG snapshots. Share only the processed picture through the clean output window, or use it as a source for OBS Virtual Camera.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Webcam/releases/latest/download/Webcam-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Webcam/releases/latest/download/Webcam-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Webcam/releases/latest/download/Webcam-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Webcam/releases/latest/download/Webcam-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Webcam** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Webcam.exe`. Keep `rusty-webcam-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Webcam.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Webcam-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Webcam/releases/latest/download/SHA256SUMS.txt) from the same release.

## Start a preview

1. Select **Find cameras**. Choose an input and **Prefer 720p**, **Prefer 1080p** or **Shared**. The first two request a nearby mode at roughly 30 fps; Shared leaves the format to Windows.
2. Select **Start camera** and allow camera access if Windows asks. The preview shows the input size, output size and processing rate. Nothing goes to the clean output until you explicitly send it.
3. **Freeze** holds the processed picture. **Mute** clears it and sends black. Both leave the camera on. **Resume** or **Unmute** waits for a fresh picture; if output is still enabled, it becomes live again. **Stop** releases the device, forgets the sampled room and blanks the output. Stop before changing cameras.

## Frame the shot and adjust color

In **Framing**, choose 16:9, 4:3, square or vertical and a short edge of 360, 720 or 1080 pixels. The picture fills the canvas without stretching. Rotate, mirror, crop individual edges or zoom up to 4×. Drag the preview to pan, or use **Across** and **Down**. Panning needs room left by the crop or zoom. The grid appears only on the preview; mirroring also changes snapshots and clean output.

In **Color**, choose a filter and adjust light, contrast, saturation and warmth. These adjustments affect the camera image, not the replacement picture. Resume video before editing a frozen or muted look.

## Change the background

Choose **Blur**, **Solid**, **Gradient** or a photo in **Background**. You can also drop a local JPEG or PNG onto Webcam. Then choose how to separate the foreground:

- **Oval** keeps a fixed region sharp. Center it on the subject and adjust its width, height and softness.
- **Color key** removes a saturated backdrop. Try green or blue, raise tolerance until the backdrop disappears, and use spill reduction on edges. Avoid wearing the key color.
- **Room** compares frames with a reference image. Keep the camera still, choose **Sample empty room** and step out before the three-second countdown ends. Return once the sample is ready. Resample if lighting or camera position changes. Sampling disables clean output; check the result before sending again.

These are visual effects, not person detection or reliable privacy masks. Motion, shadows and similar colors can reveal background details or remove parts of a subject.

## Save scenes and snapshots

In **Scenes**, try a built-in look or name and save your current settings. Select a saved scene to apply it, or **Swap with previous look** to compare. Updating or deleting a scene asks for confirmation. The library holds up to 24 scenes. A photo scene references the original path; keep that file in place. If it moves, choose the replacement and update the scene.

**Snapshot** saves the current processed frame as a PNG in `%LOCALAPPDATA%\Rusty\Webcam.WinUI\Snapshots`. **Save as** lets you choose another location. Use **Show last** to find the file. Existing files are never replaced. To capture a specific instant, freeze first.

## Use OBS Virtual Camera

Webcam does not install a driver or register itself as a system camera. This optional workflow uses OBS Studio with Virtual Camera available.

1. Select **Open clean output**. The borderless window starts black, behind other windows. Drag it to move it. In **Output**, choose **Fit screen**, **1:1** for canvas resolution, or **Half**. Keep it open and restored.
2. In OBS, add a **Window Capture** source and select **Rusty Webcam - Clean Output**, not the controls or the whole display. Choose Windows Graphics Capture and turn off **Capture Cursor**.
3. Select **Send picture** in Webcam. Inspect the OBS preview, fit the source to the OBS canvas and match its aspect ratio. Changing the canvas, resizing the clean window, applying a scene or restarting the camera requires sending again.
4. In OBS choose **Start Virtual Camera**. Select **OBS Virtual Camera** as the camera in the meeting app. Do not select it as Webcam's own input; that creates a feedback loop.
5. Use **Blank output** to keep previewing privately. Before closing the output, verify black in OBS, then stop Virtual Camera in OBS and stop the camera in Webcam. Other apps may hold the last frame if a source disappears.

## Shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+M / Ctrl+F | Toggle mute / freeze |
| Esc | Mute, without toggling back on, in either video window |
| Ctrl+Alt+M | Global mute while the clean window is open, if available |
| Ctrl+Q | Stop the camera |
| Ctrl+S / Ctrl+Shift+S | Quick snapshot / Save as |
| Ctrl+1 through Ctrl+5 | Framing, Background, Color, Scenes, Output |
| Ctrl+B | Toggle the compact sidebar |

## Privacy

Webcam works offline. Device discovery and camera start are separate actions. No microphone is requested, and there is no automatic recording, uploading or background service. The preview, frozen frame and room reference are in memory. Appearance, `scenes.json` and quick snapshots live under `%LOCALAPPDATA%\Rusty\Webcam.WinUI`. Synced or shared folders can expose files through their own services. The clean window is visible on your desktop; OBS and meeting apps control their own recording and transmission.

## Limits and troubleshooting

- Use a current Windows 10 or 11 desktop with a Windows-compatible color camera. Windows N may need the Media Feature Pack. If no picture arrives, check the physical shutter, **Settings → Privacy & security → Camera** (or **Privacy → Camera** on Windows 10) and desktop-app access. Close other camera apps or try **Shared**, then refresh and select the device again.
- The camera must supply CPU-readable video, at most 4096 pixels on either axis and about 8.8 MP. Actual frame rate depends on the device and processor. Try 720p input, a smaller canvas or a solid background if motion lags.
- If OBS is black, check the selected window, **Send picture**, mute and any pending room sample. Reopen the clean window at **Fit screen**, reselect the source, or try BitBlt in OBS. If the global shortcut is unavailable, use **Mute** or focus the clean window and press Esc.
- Background images are limited to 48 MiB, 24 MP and 8192 pixels per side. If a photo fails to load, the current look stays in place. If the scene library is damaged, saving is disabled: back up `scenes.json`, repair or move it, then reopen Webcam.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

From Hub or a shortcut, `Webcam.exe --handoff "C:\Example\Studio.png"` uses the same import flow as a drop. Load a single PNG or JPEG as a background without starting the camera.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Webcam.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyWebcam.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Webcam.exe` in the build output. Keep `rusty-webcam-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use stable Rust for MSVC, Visual Studio C++ build tools and the Windows SDK. Run `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`. Tests use generated pictures, Windows software bitmaps and a memory DIB, not a real camera. They exercise effects, mute and freeze transitions, presets and PNG reopening.

For a WinUI build, run `.\release.ps1 -Architecture x64` or `.\release.ps1 -Architecture arm64` with the corresponding Rust target and MSVC libraries installed. Run the tests on the target architecture when cross-compiling.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.

# ADR-0011: Windows Packaging (WiX MSI and Portable Zip)

- Status: Accepted
- Date: 2026-12-20
- Task: M7-18

## Context

`TASKS.md` M7-18 requires a Windows installer (WiX or MSIX) and a portable zip containing
`umbra-app.exe`, separately linked LGPL FFmpeg DLLs, OpenColorIO config, fonts with OFL
texts, WGSL shaders, presets, keymaps, no neural model weights (ADR-0008), `.umbra` file
associations, per-user settings storage, and clean uninstall preserving user data.

## Decision

Choose **WiX Toolset v4/v5 MSI** (`packaging/windows/dsd-umbra.wxs`) paired with a
**portable zip** (`dist/installer/DSD-Umbra-<version>-win-x64-portable.zip`).

Reasons:
1. WiX MSI builds headlessly on Windows CI with zero developer-mode sideloading or code
   signing certificate requirements during local packaging (unlike MSIX packages, which
   require signing and reject unsigned installs on stock Windows 11 machines).
2. MSI natively supports `.umbra` `ProgId` file association, per-machine (`ProgramFiles64Folder`)
   installation, and strict preservation of `%APPDATA%\DSD Umbra` user projects, presets,
   and keymap overlays on uninstall.
3. Separate dynamic FFmpeg DLLs satisfy LGPL-2.1-or-later relinking requirements (ADR-0005).

## Consequences

- `tools/package_windows.ps1` always stages `dist/latest/` and produces the portable zip.
- If the `wix` CLI is installed on the host, the script also compiles the `.msi` into
  `dist/installer/`. If `wix` is absent, packaging records the host dependency cleanly
  without downloading installers unprompted.
- Code signing of the `.msi` and `.exe` for SmartScreen distribution remains a Licensor
  release step requiring an EV/OV signing certificate.

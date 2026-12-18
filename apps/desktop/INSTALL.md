# Install Nexus

This page says how to install, update and verify Nexus Desktop and the `nexus` CLI on macOS, Windows and Linux.
It is for people who install Nexus, and for anyone who answers their questions.
Each row says what works today and what is coming.

## Pick a download

| System | How | Today |
| --- | --- | --- |
| macOS 11 or later, Apple silicon or Intel | `.dmg`, or the one-line installer under [macOS](#macos) | Works. Signed and notarized. |
| macOS, with Homebrew | Not available yet | Coming, when the tap is public. |
| Windows 10 and 11, 64-bit | `.exe` installer, or `$env:NEXUS_INSTALL_APP = 'desktop'; irm https://api.nexus.inc/install.ps1 \| iex` | Works. Not code-signed yet. |
| Linux x86_64, glibc 2.35 or later | `.tar.xz`, or the one-line installer under [Linux](#linux) | Works. |
| Linux: Debian, Ubuntu, Fedora, openSUSE, any distribution | `.deb`, `.rpm`, AppImage | Coming. |
| Arch Linux | AUR `nexus-desktop-bin` | Coming, with an AUR account. |
| The CLI, macOS and Linux | `curl -fsSL https://nexus.inc/install.sh \| bash` | Works. |
| The CLI, Windows (PowerShell) | `irm https://api.nexus.inc/install.ps1 \| iex` | Works. |
| The CLI, with Homebrew | Not available yet | Coming, when the tap is public. |
| The CLI, Arch Linux | AUR `nexus-inc-cli-bin` | Coming, with an AUR account. |

The download page is <https://nexus.inc/download>. It always offers the newest stable release.
Every stable file also has a fixed address:

```text
https://downloads.nexus.inc/desktop/stable/<version>/<file>
https://downloads.nexus.inc/desktop/stable/latest.json      the newest stable version, with each file's URL and sha256
```

There is no Linux arm64 build of the desktop app.
The CLI has builds for macOS (arm64, x86_64), Linux (arm64, x86_64) and Windows (x86_64).

## macOS

1. Download `nexus-desktop-<version>-macos-arm64.dmg` for Apple silicon, or `-macos-x86_64.dmg` for an Intel Mac.
2. Open it and drag Nexus to Applications.
3. Open Nexus from Applications.

Or install it with one command. It downloads the newest stable release, checks its SHA-256, its signature and its
notarization, copies Nexus to Applications and opens it:

```sh
curl -fsSL https://raw.githubusercontent.com/nexus-xyz/nexus/main/apps/desktop/packaging/install/install.sh | sh
```

`https://nexus.inc/install` and `https://nexus.inc/install.sh` install the CLI, not the app: see [The CLI](#the-cli).

A Homebrew cask is coming, once its tap is public. Until then, use the `.dmg` or the command above.

## Windows

```powershell
$env:NEXUS_INSTALL_APP = 'desktop'; irm https://api.nexus.inc/install.ps1 | iex
```

Without `NEXUS_INSTALL_APP`, this script installs only the CLI. With `desktop`, it reads the stable channel's
manifest, downloads the installer, checks its SHA-256 and runs it. You can also download
`nexus-desktop-<version>-windows-x86_64.exe` and run it. Then SmartScreen may say "Windows protected your PC": click
"More info", then "Run anyway". The warning goes away when the installer is code-signed.
The installer is not code-signed yet. To check the file first, compare `Get-FileHash` of the `.exe` with its line in
`SHA256SUMS` from the same release: see [Verify a download](#verify-a-download).

The installer installs for your user only, in `%LOCALAPPDATA%\Programs\Nexus`. It needs no administrator rights.

## Linux

```sh
curl -fsSL https://raw.githubusercontent.com/nexus-xyz/nexus/main/apps/desktop/packaging/install/install.sh | sh
```

This is the desktop app's installer. `https://nexus.inc/install` installs the CLI, not the app.
The script installs the tarball in `~/.local/share/nexus-desktop-gpui` and adds Nexus to the app menu.
To install the tarball by hand:

```sh
tar -xJf nexus-desktop-<version>-linux-x86_64.tar.xz
nexus-desktop-<version>-linux-x86_64/install.sh     # adds Nexus to the app menu and opens nexus:// links
```

Move the folder where you want to keep it before you run `install.sh`. Run it again after a move.

Once the system packages ship, one is simpler to remove:

```sh
sudo apt install ./nexus-desktop_<version>_amd64.deb          # Debian, Ubuntu
sudo dnf install ./nexus-desktop-<version>-1.x86_64.rpm       # Fedora
chmod +x nexus-desktop-<version>-linux-x86_64.AppImage && ./nexus-desktop-<version>-linux-x86_64.AppImage
yay -S nexus-desktop-bin                                      # Arch, from the AUR, once it is published
```

The `.deb`, the `.rpm` and the AUR package install to `/opt/nexus-desktop` and put `nexus-desktop-gpui` on `PATH`.

## The CLI

```sh
curl -fsSL https://nexus.inc/install.sh | bash               # macOS, Linux
nexus auth login
```

On Windows, run this line in PowerShell. It needs no administrator rights:

```powershell
irm https://api.nexus.inc/install.ps1 | iex
```

It checks the download's SHA-256 and installs `nexus.exe` in `%LOCALAPPDATA%\Nexus\bin`, on your user `PATH`.
Open a new terminal, then run `nexus auth login`.
To install Nexus Desktop with it, set `NEXUS_INSTALL_APP` first: `all` installs the CLI and the app, `desktop` only the app:

```powershell
$env:NEXUS_INSTALL_APP = 'all'; irm https://api.nexus.inc/install.ps1 | iex
```

The app's installer is not code-signed yet, so SmartScreen may warn.

On Arch Linux, once the AUR package is published, `yay -S nexus-inc-cli-bin` installs it too.
The AUR's `nexus-cli` and `nexus-cli-bin` are other projects.

## Updates

- **The desktop app updates itself** when you installed the `.dmg`, the Windows `.exe` or the Linux `.tar.xz`.
  It checks at start and every 30 minutes, downloads in the background and checks the signature.
  Settings, App shows the version and a "Check for updates" button.
- **Package managers update their own copies.** The app's updater is off inside the `.deb`, the `.rpm`, the AppImage
  and the AUR package. Use `apt upgrade`, `dnf upgrade` or your AUR helper. For an AppImage, download the new one.
- **Homebrew**: the cask follows the app's own updates. `brew upgrade --cask --greedy nexus-desktop` also updates it.
  Update the CLI with `brew upgrade nexus-cli`.
- **The CLI**: run `nexus update`. Do not run it on a copy that Homebrew or the AUR installed.
- **Organizations** can turn off the app's updater with a managed policy. Then the organization's own tooling updates it.

The app reads <https://downloads.nexus.inc/desktop/stable/latest.json>.
A version folder is written once and never changes, so a version number always means the same files.

## Verify a download

Every file comes with a sha256 sum and a signature.

**Checksum.** `SHA256SUMS` sits beside the files of each version:

```sh
curl -fsSLO https://downloads.nexus.inc/desktop/stable/<version>/SHA256SUMS
sha256sum --ignore-missing -c SHA256SUMS                     # Linux
grep macos-arm64.dmg SHA256SUMS | shasum -a 256 -c          # macOS (macos-x86_64.dmg on Intel)
```

On Windows, compare `Get-FileHash .\nexus-desktop-<version>-windows-x86_64.exe` with the line in `SHA256SUMS`.

**Signature.** Each file has a `<file>.sig`, a minisign signature in base64. The app checks it before every update.
To check it yourself:

```sh
curl -fsSLO https://downloads.nexus.inc/desktop/stable/<version>/<file>.sig
base64 -d <file>.sig > <file>.minisig
minisign -Vm <file> -x <file>.minisig -P RWTV2Wtv4DxFZxnhT0+hFNuyZIK1OFMlMGRqiJ2yIehs0afs4/KW1Oon
```

minisign prints "Signature and comment signature verified" and a trusted comment with the file name and version.
`apps/desktop/packaging/updater-keys-stable.txt` lists the keys a stable build trusts.

**macOS signature.** Apple checks it when you open the app. To check it by hand:

```sh
spctl -a -vv /Applications/Nexus.app          # "accepted", "source=Notarized Developer ID"
codesign -dv --verbose=2 /Applications/Nexus.app 2>&1 | grep -E 'Identifier|TeamIdentifier'
```

The bundle identifier is `xyz.nexus.desktop-gpui`.

## Uninstall

- macOS: drag Nexus from Applications to the Trash. With Homebrew, `brew uninstall --cask --zap nexus-desktop` also
  removes its settings.
- Windows: Settings, Apps, Nexus, Uninstall. For the CLI, delete `%LOCALAPPDATA%\Nexus` and remove its `bin` folder from your
  user `PATH`.
- Linux tarball: delete the folder and `~/.local/share/applications/nexus-desktop-gpui.desktop`.
- Linux packages: `sudo apt remove nexus-desktop`, `sudo dnf remove nexus-desktop` or `sudo pacman -R nexus-desktop-bin`.

## Not yet

- An apt and a dnf repository, so that the system updater finds new versions. Both need a signing key.
- Code-signed Windows installers, and a winget package after that.
- A cask in homebrew-cask itself.
- Linux arm64 builds of the desktop app.

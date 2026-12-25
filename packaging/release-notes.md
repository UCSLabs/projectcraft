<!-- The next release's text on GitHub, as it is written here. Bring it up to date in the pull request that sets the version. -->
ProjectCraft is a project scheduling program for Windows, macOS, Linux, FreeBSD and the browser. **This is an early test build: keep a copy of any plan you open with it.**

## Which file

| System | File |
|---|---|
| Windows | `windows-x64.msi` (or `x86`, `arm64`); `-portable.zip` needs no installing |
| macOS 11 or later | `macos-universal.dmg` |
| Debian, Ubuntu, Mint | `.deb` |
| Fedora, openSUSE | `.rpm` |
| Other Linux | `.flatpak`; or `.AppImage`, which needs glibc 2.35 or later (2022) |
| FreeBSD | `freebsd-x86_64.tar.gz` |
| A browser | `web.zip`: put it on a web server, or run one on your own computer (`HOSTING.md` in it) |

`SHA256SUMS.txt` has every file's checksum, and `gh attestation verify <file> -R UCSLabs/projectcraft` says which build made it.

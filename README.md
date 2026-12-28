# Lily Launcher

Installs, updates and starts [PNRxA](https://github.com/PNRxA)'s games: one window, one button per game.

![The launcher with five games: one to update, one being installed, two to play, one not released yet](docs/library.png)

*The releases in this picture are made up.*

Games come straight from their GitHub releases, are checked against the published SHA-256 checksum, and are kept
up to date by themselves (there is a switch for that). Installed games start without the internet, too, and a game
that is running is never touched. The launcher updates itself the same way.

## Download

From [the latest release](https://github.com/PNRxA/lily-launcher/releases/latest):

| System | File | First start |
| --- | --- | --- |
| Windows 10 or later | `…-windows-x86_64.zip` | Unpack it. Windows may warn about an unknown publisher: *More info*, then *Run anyway*. |
| macOS 11 or later | `…-macos-universal.zip` | Move the app to *Applications*. macOS refuses the first start: open *System Settings*, *Privacy & Security*, and choose *Open Anyway*. |
| Linux, glibc 2.35 or later | `…-linux-x86_64.tar.gz` | Unpack it and start `lily-launcher`. On X11 it needs `libxkbcommon-x11`, which most desktops have. |

If the latest release has no file for macOS yet, take it from
[the one before](https://github.com/PNRxA/lily-launcher/releases).

The programs are not signed, hence the warnings. Put the launcher in a folder of your own, not in *Program Files* or
`/usr`, so that it can update itself. On macOS move it to *Applications* in Finder and start it from there; if you are
not an administrator, to a folder named *Applications* in your home folder. From elsewhere, such as straight from the
downloads, it may only be able to open the download page.

Games and settings are in `%LOCALAPPDATA%\lily-launcher\data`, `~/Library/Application Support/lily-launcher` or
`~/.local/share/lily-launcher`. Saved games are not in there; each game keeps its own.

## Adding a game

1. Add an entry to [`games.toml`](games.toml), which explains its fields.
2. Add a 16:9 picture as `assets/covers/<id>.png` or `.jpg`, about 960 × 540.

Launchers that are already installed read both from the `main` branch, so nothing has to be released for that.

### What a game's release has to look like

The launcher takes the newest published release that has a download for the player's system. Drafts and prereleases do
not count, and until the download is there it says "v1.2.0 is being built", or after three hours that there is none.

A system's archive may be added later, as macOS often takes longer to build. Its players keep the version before until
then, and the launcher finds the new one by itself. Never replace the archives that are there: to those who have them,
other files are an update.

- The tag is a version: `v1.2.0`. The higher one is the newer one.
- One archive per system, `.zip` or `.tar.gz`, with these words in its name, as in `hearthmoor-1.2.0-linux-x86_64.zip`:
  - Linux: `linux`
  - Windows: `windows` or `win64`
  - macOS: `macos`, and `universal`, `arm64` or `x86_64`
- Servers go in archives of their own with `server` in the name; the launcher leaves those alone.
- Inside, at the top or in a single folder: the `.exe`, the `.x86_64`, or the `.app`. If there is more than one, name the
  right one in `games.toml`.

GitHub computes the checksums by itself. Where it has none, a `SHA256SUMS` file in the release does. An archive that is
added later needs its line in there first.

## Developing

It is written in Rust, with [egui](https://github.com/emilk/egui).

```sh
cargo run                          # the launcher, with the real releases
cargo run --example fake-github    # made-up releases to try everything with; says how to use them
cargo test
```

`src/engine.rs` does the work on a thread of its own and tells the window, in `src/ui/`, what to show.
`tools/art.py` makes the icon and the covers.

## Releasing the launcher

1. Set the version in `Cargo.toml`, run `cargo check` to have it in `Cargo.lock` too, and push.
2. On GitHub, open *Actions*, *Release*, *Run workflow*, and tick *publish*. Or run
   `gh workflow run release.yml -f publish=true`.

The [workflow](.github/workflows/release.yml) builds and tests it for all systems. Once Linux and Windows have
succeeded, it makes the tag and the release, like `v0.2.0`, with their archives. The one for macOS is added when it is
ready, which can take hours, as GitHub has few Macs. Without *publish* it is a trial, and nothing is released.

GitHub lists the changes in the release by itself. What you write in *notes*, in Markdown, goes above that. The field
has only one line, so write `\n` where a new line should start. Longer notes are easier from a file:
`gh workflow run release.yml -f publish=true -F notes=@notes.md`. There, too, a `\n` in the text becomes a new line.

Publishing a release on GitHub by hand, with the version as its tag, still works: the workflow then attaches the
archives to it. Prereleases can only be made that way.

If something fails on the way, choose *Re-run failed jobs*. If that was only macOS, it is repeated alone and nothing
that is published changes. While a Mac is still awaited, GitHub offers this only after *Cancel workflow*. If `main` got
a change to a workflow file in the meantime, GitHub may refuse to make the release; then start the workflow anew.

## Fonts

[Fraunces](assets/fonts/Fraunces-OFL.txt) and [Nunito](assets/fonts/Nunito-OFL.txt), both under the SIL Open Font
License. The licences of everything else in the program are in `THIRD-PARTY.txt`, next to it.

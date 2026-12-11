# Radar

[![CI](https://github.com/d1dac0/radar/actions/workflows/ci.yml/badge.svg)](https://github.com/d1dac0/radar/actions/workflows/ci.yml)

A desktop app for searching [Radicle](https://radicle.xyz) repositories, issues and patches. You don't need to clone or seed anything first.

Radar puts a [GPUI](https://github.com/zed-industries/gpui) interface on the search logic from [rad-meta](https://github.com/killerdevildog/rad-meta), a command-line tool for the [search.radicle.xyz](https://search.radicle.xyz) API.

![Radar showing search results and the reading pane](docs/screenshot.png)

*The screenshot uses the sample data from `dev/mock_search.py`.*

## What it does

- **Search** the Radicle network as you type.
- **Filter** results by type: repos, issues or patches.
- **Browse** the latest repos, issues and patches.
- **Read** a result in the side pane: description, seed count, open patches and issues, delegates by name and the head commit.
- **Read the README** of a repository, formatted: headings, lists, links, code, quotes and tables. Text can be selected and copied, and links open in the browser.
- **Copy** the RID, the web link or the `rad clone` command with one click.
- **Open** any result on app.radicle.xyz.
- **Light or dark**, following your system setting.
- **Remembers** the window's size and position.
- **Save** results to a local index. Radar uses the same file as rad-meta (`~/.rad-meta-index.json`), so the app and the CLI share what you saved.

## Download

Get the latest build from the [releases page](https://github.com/d1dac0/radar/releases/latest).

| System | File | Then |
| --- | --- | --- |
| Windows | `radar-windows-x64.zip` | Unzip and run `radar.exe`. |
| macOS (Apple silicon) | `radar-macos-arm64.zip` | Unzip and open `Radar.app`. It is not signed, so the first time right-click it and choose **Open**. |
| Linux | `radar-linux-x64.tar.gz` | Unpack and run `./radar`. `radar.desktop` and `radar.png` are there for a menu entry. |

## Build and run

You need a recent stable [Rust toolchain](https://rustup.rs). GPUI tracks the latest stable release, so run `rustup update stable` first if the build complains.

```sh
git clone https://github.com/d1dac0/radar.git
cd radar
cargo run --release
```

Pass a search on the command line to open with it already running, with the top hit open:

```sh
cargo run --release -- heartwood
```

`rust-toolchain.toml` pins the Rust version GPUI 0.3 needs. rustup installs it the first time you build.

Platform notes:

- **Windows:** install the Visual Studio C++ build tools and the Windows SDK.
- **macOS:** install the Xcode command line tools.
- **Linux:** see the [GPUI setup guide](https://gpui.rs/get-started) for the system packages.

## Keyboard

| Keys | Action |
| --- | --- |
| `Ctrl K` (`Cmd K` on macOS) | Focus the search box and select its text |
| `Ctrl C` / `Ctrl A` | Copy, or select all, in the reading pane or the search box |
| `Enter` | Search now, without waiting for the pause |
| `Up` / `Down` | Move through the results |
| `Ctrl O` | Open the selected result in the browser |
| `Ctrl D` | Save or remove the selected result |
| `Esc` | Close the reading pane |
| `Tab` / `Shift Tab` | Move between the search box, the sidebar, the tabs, the list and the buttons |
| `Enter` or `Space` | Press the focused control |

## Configuration

![Radar in the light theme, showing a repository and its README](docs/light.png)

Radar follows the system's light or dark setting. Set `RADAR_THEME` to `light` or `dark` to choose one yourself.

Set `RADICLE_SEARCH_BASE_URL` to point Radar at a different search server. The default is `https://search.radicle.xyz`. rad-meta reads the same variable.

### When the search service is down

search.radicle.xyz is the only search service for Radicle. If it does not answer, Radar falls back to a seed node:

- It sends your search to the node, which answers with the matching repositories in about a second. Nothing is downloaded ahead of time.
- The node matches on repository names, so it finds fewer results than the search service does.
- A notice above the results says so. It shrinks to one line after eight seconds, and you can hide it.
- The fallback covers repositories only, so the Issues and Patches tabs and the Latest issues and Latest patches views are hidden until search is back.
- Radar goes back to the search service by itself after two minutes, or when you click **Try search again**.

![Radar showing repositories from the seed node, with the fallback banner](docs/fallback.png)

The seed node is `https://iris.radicle.xyz`. Set `RADICLE_SEED_BASE_URL` to use another one. Saved results work offline either way.

## Project layout

| File | Purpose |
| --- | --- |
| `src/api.rs` | API types, the query call and the local index, ported from rad-meta. Also the seed node calls: fallback search and repository detail. |
| `src/app.rs` | The window: sidebar, result list and reading pane. |
| `src/text_input.rs` | The search box. Adapted from GPUI's `input` example. |
| `src/markdown.rs` | Markdown for READMEs and descriptions: parsing and layout. |
| `src/selectable_text.rs` | Text in the reading pane that can be selected, copied and clicked. |
| `src/theme.rs` | The dark and light palettes, and the icons compiled into the binary. |
| `build.rs` | Puts the app icon into the Windows executable. |
| `assets/app/` | The app icon (`dev/make_icon.py` draws it) and the Linux desktop entry. |
| `src/window_state.rs` | Saves and restores the window's size and position. |

Run the tests with `cargo test`. They include tests that drive the whole window with simulated clicks and keys, against canned answers. Two tests talk to the real services and are skipped by default; run them with `cargo test -- --ignored`.

## Working offline

`dev/mock_search.py` is a small local server that answers like the search API, with made-up sample data. Use it for interface work, or when search.radicle.xyz is unreachable:

```sh
python dev/mock_search.py
RADICLE_SEARCH_BASE_URL=http://127.0.0.1:47821 cargo run -- sample
```

On Windows, `dev\screenshot.ps1` starts the app against that server and saves a picture of its window.

## Checks and releases

Every push and pull request is formatted, linted and tested on Windows, macOS and Linux by `.github/workflows/ci.yml`.

To release, push a version tag:

```sh
git tag v0.1.0
git push origin v0.1.0
```

`.github/workflows/release.yml` then builds the three packages and attaches them to a GitHub release with generated notes.

## How the work is planned

The backlog lives in [GitHub issues](https://github.com/d1dac0/radar/issues). Epics group user stories, each story has acceptance criteria, and milestones are the sprints.

## Credits and licence

Radar is MIT licensed. See [LICENSE](LICENSE).

It includes code from rad-meta (MIT, Quaylyn Rimer) and from GPUI's examples (Apache-2.0, Zed Industries). See [NOTICE](NOTICE) for details. Radar is not affiliated with Radicle, Zed Industries or the rad-meta author.

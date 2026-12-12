# Radar

[![CI](https://github.com/d1dac0/radar/actions/workflows/ci.yml/badge.svg)](https://github.com/d1dac0/radar/actions/workflows/ci.yml)

A desktop app for searching [Radicle](https://radicle.xyz) repositories, issues and patches. You don't need to clone or seed anything first.

Radar puts a [GPUI](https://github.com/zed-industries/gpui) interface on the search logic from [rad-meta](https://github.com/killerdevildog/rad-meta), a command-line tool for the [search.radicle.xyz](https://search.radicle.xyz) API.

![Radar showing search results on the left and a repository with its README on the right](docs/screenshot.png)

*Real data from the Radicle network, on a day the search service was down and Radar was answering from a seed node.*

## What it does

- Search the Radicle network as you type.
- Filter results by type: repos, issues or patches.
- Browse the latest repos, issues and patches.
- Pick up where you left off: the start screen offers your last 10 searches again, and **Clear** forgets them.
- Each issue and patch says which repository it belongs to, in its row and in the reading pane, where **Show repository** opens it in Radar.
- See the **Most seeded** repositories: a seed node's repositories, ordered by how many nodes seed them, each row with its seed count. Only code projects are listed. If the node doesn't answer in that order, Radar sorts its first page itself and says that it is that node's first page, not the network's top.
- See what a seed node's operator **Featured** (pinned), with the node named in the heading.
- Sort any list with the sort button above it: by seeders, open issues, open patches or name, or back to the list's own order. Only the counts the list has are offered. Sorting asks for nothing new, keeps the open result open, and each view keeps its own sort until Radar closes. In Most seeded, **Recently updated** orders the 30 most seeded by their last commit; the heading says it covers those 30.
- Read a result in the side pane: description, seed count, open patches and issues, delegates by name and the head commit.
- Read the README of a repository, formatted: headings, lists, links, code, quotes and tables. Text can be selected and copied, one block at a time, and links open in the browser. Each code block has a **Copy** button that copies all of it. Relative links (`docs/guide.md`) open that file on radicle.network; pictures are not drawn, but show as a link named by their description that opens the picture. Links to a heading in the same README (`#usage`) stay plain text. A very long code block, list or table, or a README that isn't Markdown, is drawn in parts of 100 lines, or 50 items or rows, so a selection there reaches one part at a time. A README is cut at 400,000 characters and a description at 20,000, with a note.
- Copy the RID, the web link or the `rad clone` command with one click.
- Open any result on [radicle.network](https://radicle.network), Radicle's web explorer, through the seed node that answered for its repository (the first one set, until one has).
- Select and copy any text in the reading pane. Web addresses in it open in the browser.
- Make the reading pane's text bigger or smaller with `Ctrl +` and `Ctrl -`; Radar remembers the size.
- Scrolls smoothly: a wheel notch or a scroll key glides the reading pane and the result list to the new place. Radar keeps motion to a minimum when Windows' **Animation effects** setting is off.
- Keeps working when search is down by asking a seed node instead. See [below](#when-the-search-service-is-down).
- Use it with the keyboard alone. Every control is reachable with Tab. Screen readers get names, states and the text of each result and of the reading pane; see [accessibility](docs/accessibility.md).
- Light or dark, following your system setting, or the one you pick in **Settings**.
- In English, Chinese, Spanish, French or Brazilian Portuguese. See [languages](#languages).
- A **Settings** panel (the sliders button at the bottom of the sidebar) for the theme, the language and the update check, with a button that opens the log folder and a list of every keyboard shortcut. Icon buttons and text cut short show their full text when the pointer rests on them.
- Remembers the window's size and position.
- Save results to a local index. Radar uses the same file as rad-meta (`~/.rad-meta-index.json`), so the app and the CLI share what you saved. Opening **Saved** reads the file again, so what rad-meta saved shows up, and a saved repository's name, description and date are brought up to date when you open it. **Undo** under "Removed" puts a removed result back. Messages about a problem stay until you close them.
- Says when a newer version is out, with a link to it. The sidebar shows the version you have.
- Explains itself the first time, with a short welcome and a way to browse the latest repositories.

If you use Radicle:

- See what you already have. Results whose repository is already on this computer say **On this computer**. Radar only lists the names in Radicle's storage folder (`$RAD_HOME/storage`, or `~/.radicle/storage`); it doesn't run or change anything.
- Clone with rad. If the `rad` command is installed, **Clone with rad…** in the reading pane asks for a folder and runs `rad clone` there, then says where the copy went or why it failed. **Cancel** stops it; so does closing Radar, and a clone still running after 10 minutes is stopped.

## Download

Get the latest build from the [releases page](https://github.com/d1dac0/radar/releases/latest). The latest release is 0.2.1.

| System | File | Then |
| --- | --- | --- |
| Windows | `radar-windows-x64.zip` | Unzip and run `radar.exe`. |
| macOS (Apple silicon) | `radar-macos-arm64.zip` | Unzip and open `Radar.app` in the `radar` folder. It is not signed, so the first time right-click it and choose **Open**. |
| macOS (Intel) | `radar-macos-x64.zip` | As above. |
| Linux (x64) | `radar-linux-x64.tar.gz` | Unpack and run `./radar`. `radar.desktop` and `radar.png` are there for a menu entry. |
| Linux (Arm, 64-bit) | `radar-linux-arm64.tar.gz` | As above. |

The builds are not signed ([why](docs/signing.md)), so Windows and macOS warn the first time you open them:

- **Windows:** SmartScreen says it protected your PC. Click **More info**, then **Run anyway**.
- **macOS:** right-click `Radar.app` and choose **Open**, then **Open** again. Or, after the first warning, allow it in System Settings, Privacy & Security.

To check that a download is the file the release built, compare its SHA-256 with the line for it in `SHA256SUMS` on the same release page:

```powershell
Get-FileHash radar-windows-x64.zip -Algorithm SHA256
```

```sh
shasum -a 256 -c SHA256SUMS --ignore-missing   # macOS
sha256sum -c SHA256SUMS --ignore-missing       # Linux
```

To check that a download was built from this repository by its release workflow, and not only that it is intact, use the [GitHub CLI](https://cli.github.com) (from 0.2.0 on):

```sh
gh attestation verify radar-windows-x64.zip -R d1dac0/radar
```

Each archive also holds `THIRD-PARTY-LICENSES`: the licences of the open source crates built into that file. `radar --version` prints the version you have.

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
| `Up` / `Down` | Move through the results. With a screen reader, Tab to the list first so each result is read out. In the open language list or sort list, move between its choices; in the settings, between the controls. |
| `Up` in the empty search box | Bring back your recent searches, newest first. Keep pressing `Up` for older ones; `Down` moves into the results. |
| `Page Up` / `Page Down` | Scroll the reading pane by a page, also from the search box |
| `Home` / `End` | Scroll the reading pane to its top or its end. In the search box they move the cursor instead. |
| `Space` / `Shift Space` | Scroll the reading pane down or up by a page, when the pane or the results list has the keyboard |
| `Ctrl O` | Open the selected result in the browser |
| `Ctrl D` | Save or remove the selected result |
| `Ctrl Z` | Undo a removal while its message is on screen |
| `Ctrl +` / `Ctrl =` / `Ctrl -` / `Ctrl 0` | Make the reading pane's text bigger, smaller, or its normal size again. Radar remembers the size. |
| `Esc` | In the search box, clear it. Otherwise close the settings, the language list or the sort list, a message about a problem, or the reading pane. |
| `Tab` / `Shift Tab` | Move between the search box, the sidebar, the tabs, the list, the start screen's suggestions, the reading pane and its buttons. While the settings are open, Tab goes round their controls only. |
| `Enter` or `Space` | Press the focused control |

## Light and dark

![Radar in the light theme, showing a repository and its README](docs/light.png)

Radar follows the system's light or dark setting and switches when you change it. To keep it light or dark, pick it under **Settings**, **Theme**; Radar remembers the choice. `RADAR_THEME` (below) wins over both, and the panel says so.

## Languages

Radar speaks English, Chinese (简体中文), Spanish, French and Brazilian Portuguese. It starts in your system's language when it is one of these, and in English otherwise.

To change it, click the language name at the bottom of the sidebar, or open **Settings**, and pick another. Radar switches at once and remembers the choice. `RADAR_LANG` (below) overrides both at each start.

Only Radar's own words are translated. Titles, descriptions and READMEs from the network, ids, addresses and raw error details stay as they are. The log stays in English so bug reports read the same everywhere.

The texts are in `locales/`, one JSON file per language. The word used for each technical term in each language, and where developers were seen using it, is in [docs/glossary](docs/glossary/README.md). A test fails when a language lacks a text or a `{placeholder}` that English has.

## Configuration

Radar needs no configuration. These environment variables change its defaults:

| Variable | What it does | Default |
| --- | --- | --- |
| `RADICLE_SEARCH_BASE_URL` | The search server. rad-meta reads the same variable. | `https://search.radicle.xyz` |
| `RADICLE_SEED_BASE_URL` | The seed nodes used for READMEs, delegate names, the fallback search, Most seeded and Featured, tried in order. One address, or several separated by commas. Overrides `seeds.txt`. | `https://oak.radicle.garden`, then `https://iris.radicle.network`, `https://rosa.radicle.network` and `https://seed.radicle.dev` |
| `RADAR_THEME` | `light` or `dark`, in place of the theme picked in Settings or the system setting. | The picked theme, then the system's |
| `RADAR_LANG` | `en`, `zh`, `es`, `fr` or `pt`, in place of the language picked in Radar or the system's. | The picked language, then the system's |
| `RAD_HOME` | Where Radicle keeps its files; Radar reads `storage` in it to mark what you already have. `rad` reads the same variable. | `~/.radicle` |
| `RADAR_UPDATE_CHECK` | `off` stops the daily check for a new version, whatever Settings says. | On, unless turned off in Settings |
| `RADAR_HISTORY` | `off` stops Radar remembering your searches. A list kept from before is still shown, so you can clear it, and is not deleted unless you click **Clear**. | On |
| `RADAR_SMOOTH_SCROLL` | `off` makes the mouse wheel and the scroll keys jump to the new place at once, instead of gliding there. | On |
| `RADAR_REDUCE_MOTION` | `on` keeps motion to a minimum: the loading placeholders don't pulse and scrolling doesn't glide. `off` keeps the motion even when the system asks for less. | Follows Windows' **Animation effects** setting; on macOS and Linux, off |
| `HTTPS_PROXY`, `HTTP_PROXY` | The proxy for `https://` and for `http://` addresses, such as `http://proxy.example:3128`. `ALL_PROXY` stands in for either when it is not set. Lower-case names work too. | No proxy |
| `NO_PROXY` | Hosts reached without the proxy, separated by commas. `example.org` also covers its subdomains; `*` covers every host. | None |

Behind a proxy, Radar connects the way your browser does when these variables are set. It trusts the certificates your system trusts (the Windows certificate store, the macOS keychain, or the usual certificate files on Linux, `SSL_CERT_FILE` included) as well as the ones built into Radar, so a network that inspects HTTPS with its own certificate works too. Only HTTP proxies are supported, not SOCKS.

Radar keeps these files. "Config" and "local data" are your system's folders: on Windows `%APPDATA%` and `%LOCALAPPDATA%`, on macOS `~/Library/Application Support`, on Linux `~/.config` and `~/.local/share`.

| File | What it holds |
| --- | --- |
| `~/.rad-meta-index.json` | Saved results, shared with rad-meta. |
| `radar/window.json` in config | The window's size and position. |
| `radar/seeds.txt` in config | Optional: other seed nodes, one address per line; `#` starts a comment. The variable above overrides it. |
| `radar/updates.json` in config | When Radar last checked for a new version, what it found, and whether the check is turned off. |
| `radar/welcomed` in config | Marks that the first-start welcome was shown. |
| `radar/language` in config | The language picked in Radar, such as `es`. |
| `radar/text-size` in config | The reading pane's text size, as a factor of the normal size, such as `1.25`. |
| `radar/theme` in config | The theme picked in Settings: `system`, `light` or `dark`. |
| `radar/recent.json` in config | Your last 10 searches that found something, newest first, shown on the start screen. **Clear** on the start screen deletes the file; `RADAR_HISTORY=off` keeps Radar from writing it. |
| `radar/radar.log` in local data | Warnings and errors, and the reason and place of a crash. It starts again past 1 MB, keeping one older copy (`radar.log.1`). It holds no search text, so you can attach its last lines to a bug report. |
| `radar/crashed` in local data | Left by a crash, so the next start says once that Radar closed unexpectedly and where the log is. Removed when that is shown. |

Once a day Radar asks GitHub for the latest release: one request to `api.github.com`, with nothing else sent. When a newer version is out, a line in the sidebar says so; **Don't check for new versions** under that line turns the check off, and **Settings** turns it off or back on. Development builds from before 0.1.0 also cached the seed node's catalogue in `radar/seed-*-v1.json` inside your system's cache folder; Radar deletes that file when it starts.

### When the search service is down

search.radicle.xyz is the only search service for Radicle. If it does not answer, Radar falls back to a seed node:

- It tries the seed nodes in order. If one is unreachable, overloaded or doesn't have the repository you opened, the next one answers. A node that was unreachable or overloaded is asked last for the next five minutes, then goes back to its place in the list; a node that only lacks one repository keeps its place. The notice names the node that answered.
- A node too old to search is still used: Radar filters the first page of its repository list.
- It sends your search to the node, which usually answers with the matching repositories in about a second. Nothing is downloaded ahead of time.
- The node matches on repository names, so it finds fewer results than the search service does.
- A notice above the results says so. It shrinks to one line after eight seconds, and you can hide it.
- The fallback covers repositories only, so the Issues and Patches tabs and the Latest issues and Latest patches views are hidden until search is back.
- While the service is down, every search goes straight to the seed nodes, so none waits for the service. Radar asks the service again in the background after 2 minutes, then 4, 8 and 16, and every 16 minutes after that. When it answers, Radar goes back to it by itself and asks again for the results on screen. **Try search again** asks it at once.

The screenshot at the top of this page shows the fallback at work. Saved results work offline either way.

## What Radar sends

Everything that leaves your computer, and where it goes:

- **What you type in the search box**, as you type, to search.radicle.xyz. While that service is down, the words go to a seed node instead (see above). The Latest views ask the same places for the newest items.
- **The id of each repository you rest on**, to a seed node, which sends back its counts, delegate names and README.
- **Most seeded** sends one request to a seed node, `/api/v1/repos/search?q=&perPage=100`: an empty search, which the node answers with its repositories, most seeded first. **Featured** sends one, `/api/v1/repos?show=pinned`. Both go to the same seed nodes as the fallback search, in the same order, whether or not search.radicle.xyz is up.
- **Recently updated**, chosen in Most seeded's sort list, sends the id of each of the 30 most seeded repositories to a seed node, one request at a time (`/api/v1/repos/<id>/commits?perPage=1`), for the date of its last commit. The dates are kept in memory for a day. Leaving the view or choosing another sort stops the requests.
- **One request a day to `api.github.com`**, asking for Radar's latest release. You can turn it off (see above).
- **The user agent `radar/<version>`**, such as `radar/0.2.0`, with each of these requests. Nothing else identifies you or your computer.

Your recent searches stay on this computer, in `radar/recent.json`; they are never sent anywhere. There is no telemetry. READMEs load no pictures: an image shows as a link, and a link opens in your browser only when you click it. A link whose text names one site but opens another, such as `github.com` leading elsewhere, asks first. Characters that hide or reorder text, such as a right-to-left override, are removed from names, titles, descriptions and READMEs before they are shown. **Clone with rad** runs `rad`, which talks to the Radicle network itself. The log stays on your computer and never holds what you searched for: a failed request is logged with the host and the kind of failure only.

## Project layout

| File | Purpose |
| --- | --- |
| `src/main.rs` | Starts the app and opens the window. |
| `src/cli.rs` | Answers `--version` and `--help` without opening a window. |
| `src/app.rs` | The window: title bar, sidebar, result list and reading pane. |
| `src/api.rs` | API types, the query call and the local index, ported from rad-meta. Also the seed node calls: fallback search and repository detail, trying each node in turn. |
| `src/local_node.rs` | A local Radicle install: which repositories it has, and cloning with `rad`. |
| `src/i18n.rs` | The languages: picking one at start, and looking up each text in `locales/`. |
| `src/updates.rs` | The daily check for a newer release. |
| `src/recent.rs` | The recent searches the start screen offers again. |
| `src/net.rs` | The shared HTTP connections: the proxy, the trusted certificates, and error text without addresses. |
| `src/log.rs` | The log file of warnings and errors. |
| `src/crash.rs` | Writes a crash to the log and tells the next start about it. |
| `src/old_files.rs` | Removes files that earlier versions left behind. |
| `src/markdown.rs` | Markdown for READMEs and descriptions: parsing and layout. |
| `src/smooth_scroll.rs` | The glide of the reading pane and the result list on a wheel notch or a scroll key. |
| `src/motion.rs` | Whether the system asks for less motion. |
| `src/selectable_text.rs` | Text in the reading pane that can be selected, copied and clicked. |
| `src/text_input.rs` | The search box. Adapted from GPUI's `input` example. |
| `src/theme.rs` | The dark and light palettes, and the icons compiled into the binary. |
| `src/window_state.rs` | Saves and restores the window's size and position. |
| `build.rs` | Puts the app icon into the Windows executable. |
| `assets/` | The interface icons, the app icon (`dev/make_icon.py` draws it) and the Linux desktop entry. |
| `dev/` | The sample search server, the screenshot script and the screen reader tree script. |
| `docs/` | Screenshots, the accessibility report, the translation glossaries, decisions (signing, `rad`), the dependency policy and past audits. |
| `tests/` | A test that runs the built program for `--version`. |
| `.github/workflows/` | The checks and the release build. |
| `deny.toml`, `about.toml`, `about.hbs` | The licences Radar accepts from its crates, and the template for `THIRD-PARTY-LICENSES`. |

Run the tests with `cargo test`. They include tests that drive the whole window with simulated clicks and keys, against canned answers. Other tests read the accessibility tree the way a screen reader does. Four tests talk to the real services (search, seed nodes, GitHub releases) and two time a very large README; they are skipped by default. Run them with `cargo test -- --ignored`.

## Working offline

`dev/mock_search.py` is a small local server that answers like the search API, with made-up sample data. Use it for interface work, or when search.radicle.xyz is unreachable:

```sh
python dev/mock_search.py
RADICLE_SEARCH_BASE_URL=http://127.0.0.1:47821 cargo run -- sample
```

On Windows, `dev\screenshot.ps1` starts the app against that server and saves a picture of its window. The window opens without keyboard focus and closes once the picture is saved. `dev\a11y-tree.ps1` does the same and writes what a screen reader sees instead.

## Checks and releases

Every push and pull request is formatted, linted and tested on Windows, macOS and Linux by `.github/workflows/ci.yml`.

To release, set the version in `Cargo.toml`, merge that, and push the matching tag:

```sh
git tag v0.3.0
git push origin v0.3.0
```

`.github/workflows/release.yml` then checks that the tag is on `main` and is `v` plus the version in `Cargo.toml`, runs the tests, builds the five packages (Windows x64, macOS Apple silicon and Intel, Linux x64 and Arm), starts each built program once, and attaches them to a GitHub release with generated notes, a `SHA256SUMS` file and a build provenance attestation. Each package carries `THIRD-PARTY-LICENSES`. If a run fails partway, re-run it: it updates the release that is there instead of failing. A Windows release build fails if the app icon can't be embedded.

The actions in the workflows are pinned to commit hashes, with their version in a comment, and `cargo-bundle` to a fixed version. Dependabot proposes updates to the actions.

## How the work is planned

The backlog lives in [GitHub issues](https://github.com/d1dac0/radar/issues). Epics group user stories, each story has acceptance criteria, and milestones are the sprints.

## Credits and licence

Radar is MIT licensed. See [LICENSE](LICENSE).

It includes code from rad-meta (MIT, Quaylyn Rimer) and from GPUI's examples (Apache-2.0, Zed Industries). See [NOTICE](NOTICE) for details. Radar is not affiliated with Radicle, Zed Industries or the rad-meta author.

## Contributing

Changes reach `main` only through a pull request whose checks pass on Windows, macOS and Linux. The working rules are in [AGENTS.md](AGENTS.md), and how dependencies are kept current is in [docs/dependencies.md](docs/dependencies.md).

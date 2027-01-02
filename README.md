# Azura Launcher

Desktop launcher for [Azura](https://alboria.org/en/azura/), the unofficial native port of
Gears of War 3 (Xbox 360) for macOS on Apple Silicon, Linux (x86-64) and Windows (x86-64), built with
[Tauri](https://tauri.app): the interface is web code (HTML, CSS and JavaScript) and a thin Rust
layer talks to the operating system.

**Its code is public so anyone can read what it does on their computer.** It is source-available
under the [PolyForm Strict License 1.0.0](LICENSE), not open source: you may read it and use it for
noncommercial purposes, but not change it or share it. The names Azura and Alboria and the artwork
are reserved ([TRADEMARKS.md](TRADEMARKS.md)).

**What is not here.** The game runtime (the recompiled game's support code, our Metal and Vulkan
backends, our changes to the ReXGlue SDK and Alboria's online client) is proprietary and lives in a
private repository. The launcher builds it on the player's machine from the *player kit* that every
published launcher bundles; this repository only pins which kit (`kit.toml`) and downloads it for a
release (`scripts/fetch-kit.sh`). There is no game code or data in either: the game is built from
each player's own copy.

What it does:

- choose the game files (a folder or a disc image) and check that they are a supported edition;
- build the runtime on the player's machine from their own `default.xex` with the player kit it
  carries, installing a C++ compiler when there is none (see Runtime and Compiler below);
- edit the runtime settings (game language, gamertag, graphics, display) that the runtime reads
  from `azura.toml`, manage the saves and show the achievements;
- sign the player in to Alboria, our online ecosystem, or let them play with a local account (see
  Account below);
- start the game and show its log;
- update itself, and with it the game, from the published releases (see Updates and releases);
- work with a mouse, a keyboard or a controller.

The interface is our own design with a theme inspired by the game. It uses only original artwork
and freely licensed fonts bundled with the app: no logos, fonts or images taken from the game or
from its publishers.

## Download

Azura and its launcher are downloaded from our website, which picks the right installer for your
system (macOS, Linux or Windows) and explains what you need before you start.

<a href="https://alboria.org/en/azura/"><img src=".github/download-button.svg" alt="Download" width="240" height="56"></a>

## Languages

The launcher follows the system language when it is one of the languages Gears of War 3 shipped
with (English, Czech, German, Spanish, French, Hungarian, Italian, Japanese, Korean, Polish,
Portuguese, Russian and Traditional Chinese) and falls back to English otherwise. The user can override it from the
language selector. Messages live in `src/locales/<code>.json`; `en.json` is the reference, and
every other file must have the same keys and placeholders:

```bash
npm test
```

## Settings split

Settings live in the app data folder (`~/Library/Application Support/com.gears3azura.launcher/`):
`runtime/azura.toml` holds what the runtime reads, under its own setting names (the game, a folder
or a disc image, is `game_data_root`), and `launcher.toml` what only the launcher uses. The launcher rewrites only its
own keys in `azura.toml`, keeping comments and anything the in-game menu wrote, and reloads the file
when its window regains focus.

The launcher only edits the settings the runtime reads at start-up: the display mode and the
render resolution. The render resolution (`render_resolution`: Automatic, 1280x720, 2560x1440 or
3840x2160) is the same setting as the Render resolution row of the game's Video menu; the runtime
turns it into the draw resolution scale and the texture memory when the game starts, and resolves
Automatic for the machine with the rule in `src/graphics.js` (2560x1440 on Pro, Max and Ultra chips
with at least 16 GB, else 1280x720). Before the first launch after an update, a scale written by an
older launcher (`draw_resolution_scale_x`, with `resolution_auto` in `launcher.toml`) becomes
`render_resolution`. Everything else (frame rate limit, anti-aliasing, motion blur, filtering, image
scaling, mouse sensitivity, bindings) is changed in the game's Options menu.
Both sides read and write the same `azura.toml`.

## Saves folder

The saves folder holds everything the game writes for the player (campaign checkpoints, profile,
downloadable content) and the Alboria identity, `identity.toml`. The player can move it from the
Saves page, which backs the saves up first ("Before moving") and is disabled while the game runs.
When they have not chosen one (`saves_folder` absent from `launcher.toml`), it is:

- macOS: `Saves` in the app data folder (`~/Library/Application Support/com.gears3azura.launcher/Saves`),
  out of Documents, which macOS guards with an access prompt. Finder hides Library, so the Saves page
  has a Show in Finder button.
- Linux and Windows: `Documents/Games Saves/Gears3-Azura` in the home folder.

On macOS, saves still in `~/Documents/Games Saves/Gears3-Azura` from a launcher that used it are
moved once, when the launcher starts and before its window opens (`saves::move_out_of_documents`):
the folder is backed up ("Before moving", without `identity.toml`, so its key is never copied) and
moved whole, with its identity, and `saves_documents_move_done` in `launcher.toml` records that it
ran. A folder the player chose is never moved. When the game is running or the move fails, the saves
stay in Documents, which is recorded as the saves folder, and the Saves page offers the move.

Because the default saves folder is inside the app data folder, an uninstaller app that removes an
application's data with it (AppCleaner and similar) also removes the saves. Players who use one
should first move the saves elsewhere from the Saves page, or untick
`~/Library/Application Support/com.gears3azura.launcher` in its list. Dragging the app to the Trash
leaves them in place.

## Backups of the saves

The backups live in `save-backups` in the app data folder, one folder each: `backup.json` (when, why,
the launcher's version, and the size and SHA-256 of every file) and `files`, a copy of every file of
the save (`save_backups.rs`). The list of a save's files is in `save_files.rs`. `identity.toml`, a
private key, is never one of them, nor are the add-ons and the cache. Backups of launchers up to
0.8.1 stay in their own folder, are still listed and restored, and are never removed.

One is made before every repair, reset, restore and move of the saves folder, which do not go on
without it. A restore or a reset puts the new files in place beside the save's and changes them in one
go: `azura-save/swap/swap.json` records it, and one cut in the middle is finished or undone before
anything uses the save again. All of it refuses while the game runs, also one that another launcher
started: a game holds a lock on `azura-save/in-use.lock` in its save (`save_files::lock`). That file never
leaves its place, and alone it means nothing. Two launchers never work on the same saves at once: each
holds a lock on `.azura-launcher.lock` in the saves folder meanwhile, and one that waits for the other more
than a few seconds refuses as if the game ran. Nothing is held during a request to Alboria
(`saves::Held::aside`), so the game can always open.

A move over other saves replaces all of them, every player's and what says whose they are, and one that
fails leaves both folders as they were (`saves::move_saves`).

## One save per account

Each Alboria account has a save of its own on a computer, and playing without an account another. The
first save is the saves folder itself and the others are `players/<n>` in it; `azura-save/save.toml`
says whose each one is (`save_accounts.rs`). The game opens the right one from `--save_account=<id>` or
`none`. A save that nobody owns goes to the account that signs in only once Alboria has said that the
account has no progress yet, always with the game closed. A runtime that does not know the option
(`azura.default.toml`, beside it, does not name it) has the first save for everybody.

A runtime with `save_account` and without the `account_progress` setting in that file does not keep the
account's progress. Then the launcher shows, asks and sends nothing of it: a save that nobody owns goes to
the first account that plays, and nothing below applies.

Before the game opens, the player is told when files of their save are missing, and chooses whether to go on.

A save that does not say whose it is, is used and removed by nobody. While its progress is not in the
account, a save can be left for another account. The save of an account deleted from this launcher stays
with no owner (`account = 0`, `ownership = "left"`), and no account gets it.

## The account's progress

An account keeps one progress in Alboria for all its computers. `account_save.rs` compares it with the
save here, which the runtime reads (`azura --read_save=<folder>`), and `accountProgress.js` shows the
windows: which save goes to the account, once, or the account's instead of the one here, with a backup
first in both cases; the finds stay in the save. Without a clear answer from Alboria, or with a save that
could not be read, nothing is sent nor replaced, and nothing is sent before the player closed the notice of
what is sent (`progress_told` in `launcher.toml`, for each account). Every request names the account it is
for, and none goes out as another one that signed in meanwhile.

The start is kept whole in `azura-save/start.json` before it is sent, and goes again as it was until it is
answered. Then come the generation and its `started_at` in `save.toml`, and the first whole copy of the save,
from the files read with the start. `azura-save/started.json` keeps the values that were sent, for the
runtime, and goes with the files it is about in a restore or a reset. `save.toml` also has the newest state
seen of the account's progress, for when Alboria is put back from a copy of its own. After that, two
generations can have the same number: which one it is, and which is the later, is told by `started_at`. With
one that started earlier than the one seen, the player is asked which to keep, only while the service says
`restored_at`, since before that it could not take the save here. In the same generation nothing is asked: the
game sends again what is missing. With no progress left there, the account starts as any other without
progress.

Every write says the build it is of (`game`): the launcher's version when `alboria_client` names a release in
the runtime's `azura.default.toml`, or `<launcher version>-dev` when it names none and always in Azura (DEV).
A test build and the release may have the same kit, so the kit does not say which one it is. The game gets the
same value as `--azura_release`, when that file has a line for it. Alboria
refuses a `-dev` build (`dev_build`): everything stays as it was, and it is not sent again by itself from
that build.

When the account has progress and a save that nobody owns is here too, the account gets a new one and that save
stays as it is. The player is told once for each account on each computer (`other_save_told` in `save.toml`), and
Saves has a row for it while it exists. From there it can be played for one run: the game starts with
`--save_account=none` and in system link, with the account still signed in, and the next Play is the account's.

Opening `src/index.html` in a browser with `?progress=<case>` shows each window
(`simulatedProgress` in `platform.js`).

## Notices of the terms

`noticeScreen.js` shows what the player has to know before going on, one notice at a time: what is sent of
the progress, and a change of Alboria's terms or privacy notice, with an account or without one. The
service names their versions in `/v1/status` (`legal_texts.rs`), and the last ones shown are in
`launcher.toml`. A new installation records those in force, which are no change for its player. When they
cannot be read nothing shows, and with a runtime without `save_account` they are not asked for. `?legal=terms,privacy` shows it in a browser.

## Runtime

The runtime is the game recompiled for this computer. Players build it with the launcher from
their own `default.xex` (`src-tauri/src/builder.rs`): the player kit (built and published by the
private runtime repository, pinned in `kit.toml`) holds everything but the game, and `kit.json` the
commands to build it, which the launcher runs with the machine's compiler. Install in the
Installation view, or Play when nothing is installed, does it: codegen with the kit's code
generator in `build/<game build>/` under the app data folder, the generated files compiled one per
core, the link, and the new runtime folder swapped in by renames, keeping the player's
`azura.toml` and logs. Each object is reused while its key matches (its source, the command, the
compiler and the generated headers the compiler reported it used), so an interrupted build
resumes. Progress arrives as `runtime-build-progress` events.

Updates: `build/<game build>/state.json` records the kit's keys, the game executable's hash, the
compiler and the objects the installed runtime was linked from. When a newer kit only changes what
the link uses (our code, the SDK libraries, the staged files) and the objects are still there, the
runtime is linked again from them in under a second; when the generated code depends on what
changed (the code generator, the manifest, the headers, the commands), or the game or the compiler
changed, it is built again, compiling only the files whose key changed. The Installation view says
which an update takes, and Play installs it before starting the game.

Where the runtime comes from, in order: `AZURA_RUNTIME_BUILD` (a build folder, copied),
`AZURA_KIT` (a kit folder, built from), a runtime build of the Azura runtime project when the
launcher runs from a checkout of it (copied, as developers do), then the kit bundled with the
launcher. To try a kit locally, `scripts/fetch-kit.sh` downloads the pinned one into `kit/<platform>/`;
point `AZURA_KIT` at it.

`cargo test builds_a_runtime -- --ignored` builds a real runtime with the launcher's code, given
`AZURA_TEST_KIT` (a kit) and `AZURA_TEST_GAME` (a game folder or disc image).

The game is the folder of the player's dump or its disc image (`.iso`), picked with either button
of the Installation view or dropped on it. A disc image is read in place (`src-tauri/src/disc_image.rs`)
and the runtime mounts it itself; see `alboria-notes:azura/player-runtime-build.md`, section 5.

## Compiler

The runtime is built on the player's machine from their own `default.xex`
(`alboria-notes:azura/player-runtime-build.md`), so the launcher needs a C++ compiler there; the Installation
view shows its state and installs one when it is missing (`src-tauri/src/toolchain.rs`). A
compiler counts only when it compiles and links a small C++23 program. On macOS it is Apple's,
from the Command Line Tools or Xcode; `xcrun` is run only once `xcode-select -p` names a folder,
since on a Mac without them it would open Apple's install dialog by itself. Installing runs
`xcode-select --install`, which opens that dialog for the player, and the launcher checks again
every few seconds until the tools are there or the dialog is closed. On Linux it is the newest
`clang++` (clang 18 or newer) on the PATH; installing runs the distribution's package manager
(apt, dnf, pacman or zypper, found from `/etc/os-release`) through `pkexec`. Image-based systems
(ostree ones such as Bazzite, and SteamOS) get the manual instructions instead. The manual command
is always shown too.

## Achievements

The Achievements section lists the game's achievements with their artwork, the gamerscore earned and
the Embry Star (named after the game's own medal), earned by unlocking all of them. The player picks a
list, a grid of badges or sections by act (`achievementsView` in `launcher.toml`).

Nothing about the achievements ships with the launcher. Their names, descriptions in every language,
gamerscore, flags and artwork are in the XDBF resource of the player's `default.xex`, which is
encrypted, so the launcher asks the runtime: `azura --game_data_root=<game> --export_achievements=<folder>`
loads the executable without a window or a GPU, writes `achievements.json` and `icons/<imageId>.png`,
and exits (`runtime/src/achievement_export.h`). The launcher runs it once per game build and keeps the
result in `achievements/<build>/` under its app data folder. The unlocks and their dates come from the
file the runtime writes in the saves folder, `achievements/<title ID>.toml`. An achievement the
original game hid (its flags lack 0x8) is sent to the interface without its name, description,
gamerscore or artwork until it is unlocked. The section stays locked, with a button to the
Installation view, until there is a valid game folder and an installed runtime to read it.

## Controllers

The launcher can be driven with a controller. `src-tauri/src/gamepad.rs` reads the controllers
(the webview's own Gamepad API depends on how each platform's WebKit was built) and sends the
interface one `gamepad-input` event per action, only while the launcher window has the focus. On
macOS it uses Apple's GameController framework, the one that receives a DualSense's input over
Bluetooth (reading the HID device gets only its connection); on Linux, gilrs.

`src/gamepadNav.js` applies the actions: the D-pad and the left stick move the focus to the nearest
control in that direction (`src/gamepad.js`, within the rail or within the section), South (A,
Cross) presses, East (B, Circle) cancels a prompt or goes back to Play, the shoulder buttons switch
sections, Start starts the game; left and right change selects and sliders. South on a text field
(the gamertag, an email, a code) opens the on-screen keyboard (`src/virtualKeyboard.js`): West deletes, North types a
space, Start is Done, East cancels. While a controller is in use, a hint bar shows its buttons with
the glyphs of its family (Xbox and Steam Deck, PlayStation, Nintendo or generic), drawn in
`src/gamepadGlyphs.js`; the mouse or the keyboard hides it again. Nothing reacts while the game
runs. A cancel button that should answer East marks itself with `data-pad-back`. A dialog over the
launcher (the welcome screen, `data-modal`) keeps the focus among its own controls while it is
open.

## Account

`src/account.js` and `src-tauri/src/alboria.rs`. The player plays with an Alboria account (the
protocol is in `alboria-notes:azura/alboria-relay.md`, sections 3 and 4.6) or with a local account. Until they
choose, also after updating from a launcher without accounts, a welcome screen asks: create an
account, sign in to one, or play locally. The choice is `account` in `launcher.toml` and sets the
game's `network_mode` in `azura.toml`: `online` for an Alboria account, `system_link` for a local
one.

- An account has no password. A 6-digit code sent to its email creates it, links this installation
  to it, moves it to another email or deletes it.
- This installation is a device of the account, with the Ed25519 key in `identity.toml` in the
  saves folder, which the game also reads; the launcher makes the file, in the game's format, when
  the game has not run yet. The key never leaves the computer and is never logged.
- When it links the device, the launcher sends the hash of the computer's own ID (section 3.2), so
  that a banned player cannot come back with a new account from the same computer.
- The gamertag lives in the account. With an Alboria account, saving a new one signs in again so
  that Alboria gives the tag for the new name; with a local account it is saved as it is typed.
- Two buttons open `https://alboria.org` in the system browser: a small "with Alboria" pill under
  the brand (hidden in the narrow layout) and one in the Account section. They go through the
  `open_alboria_site` command (`tauri-plugin-opener`), whose address is fixed in Rust, so the
  interface cannot open any other.
- Requests go to `https://api.alboria.org`, or to `ALBORIA_API_URL` for a development server
  (`ALBORIA_MAILER=console` on that server prints the codes). In a browser, `src/platform.js`
  simulates the service: the code is always 123456, and `taken@example.com` already has an account.

On Linux, building needs libudev (`libudev-dev`), and `cargo test prints_controller_events --
--ignored --nocapture` prints what each controller sends.

## Layout

| Path | What it holds |
| --- | --- |
| `src/` | The interface: plain HTML, CSS and JavaScript, no build step. Tauri serves it as is. |
| `src/fonts/` | Bundled OFL fonts and their licenses, generated by `scripts/fetch-fonts.mjs`. |
| `src-tauri/` | The native side (Rust): window, security policy and the commands the interface calls. |
| `scripts/` | Build and release scripts (`build-launcher.sh`, `release-launcher.sh`, `sign-launcher.sh`, `set-launcher-version.sh`, `fetch-kit.sh`, `kit-record.sh`), `fetch-fonts.mjs` (the bundled fonts), `generate-licenses.mjs` (the Rust crates' licenses, run before each build) and `check-action-pins.sh` (the workflows' pinned actions). |
| `versions.toml` | The game builds the launcher supports, identified by the SHA-256 of their `default.xex`, or else of its image (the code after the header), which editions differing only in the header share. The runtime repository keeps the same file for its own build; change both together. |
| `kit.toml` | The player kit each release bundles: its revision and per-platform SHA-256. |
| `test/` | Node tests for the locale, game languages, graphics, controller, build progress and achievements logic, the release scripts and the workflows' pins. |

## Requirements

- Node.js 20+ and npm.
- Rust (stable), for example `brew install rustup` and then `rustup default stable`. Homebrew does
  not put rustup on the PATH: add `/opt/homebrew/opt/rustup/bin` to it.
- On Linux, the libraries Tauri and the controller support build against: on Ubuntu,
  `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev
  build-essential libudev-dev` (as `.github/workflows/launcher-tests.yml` installs them).
- For the Windows launcher, built on Linux: LLVM with `clang-cl`, `llvm-lib` and `llvm-rc` (the
  `clang` and `llvm` packages), and NSIS (`sudo apt install nsis`).

## Run and build

From the repository root:

```bash
npm install
npx tauri dev
```

`npx tauri build` produces `Azura Launcher.app` and a `.dmg` under `src-tauri/target/release/bundle/`
on macOS, and the packages of `tauri.conf.json` on Linux (releases use the AppImage, see Updates
and releases).

### The development launcher, Azura (DEV)

`scripts/build-launcher.sh --dev` builds `Azura (DEV).app`, a launcher that lives next to the
published one without touching it. `src-tauri/tauri.dev.conf.json`, laid over `tauri.conf.json`,
gives it its own name, bundle identifier (`com.gears3azura.launcher.dev`, so its settings, runtime,
achievements and backups live in their own app data folder), icon with a DEV band and window title.
Its default saves folder is therefore its own too (`Saves` in that app data folder on macOS; the
`dev` feature gives it `Games Saves/Gears3-Azura (DEV)` in Documents on the other systems), and so
its own Alboria identity: link it to an account with a code like any new device. The `dev` feature
also turns its updater off, so it never becomes the published launcher. It installs the runtime that
`scripts/build.sh` built in the Azura runtime project (`AZURA_PROJECT` when it is compiled, or a
checkout named `Azura` beside this repository),
also once the app is copied to /Applications.

It talks to a local Alboria server by default, so test accounts never reach the real database:
start one with `npm run local` in alboria-server (API on `http://127.0.0.1:8080`, relay on
127.0.0.1, codes in that terminal). Account › Development switches it to production or another
address; the choice is kept in `alboria-server.txt` in its app data folder, changing it signs in
again (each server has its own accounts), and the game it starts gets the same server
(`--alboria_api_url`). The published launcher always uses production and shows none of this.

#### Two players on one computer

Online features (matchmaking, invitations, joining a friend) can be tried on one computer with a
second game started by hand next to the one Azura (DEV) starts. The second one needs:

- **Its own saves folder**, outside `~/Documents` (a game started outside the launcher waits on the
  Documents access prompt): copy the DEV saves folder
  (`~/Library/Application Support/com.gears3azura.launcher.dev/Saves`) there, without its `identity.toml`, so it has
  the same profile and settings.
- **Its own Alboria account**: an `identity.toml` in that folder whose `key_seed` is the key of
  another account on the local server, such as a test account made with a script that creates it
  through `/v1/account/code` and `/v1/account/verify` (the code appears in the server's terminal).
  Its `xuid` (`E000` and 12 random hex digits) and `machine_id` (a locally administered MAC, 12 hex
  digits) must differ from the first game's, or the game takes both for one console.
- **The local server's address**: `--alboria_api_url=http://127.0.0.1:8080`. Without it the game
  goes to production, which does not know the test account and refuses the sign-in (`no_account`).
- **Its own gamertag**: `--user_name=<name>`. Without it the game takes the copied profile's name,
  and the test account is renamed after the first game's player.

Started from the DEV runtime folder (`com.gears3azura.launcher.dev/runtime` in the app data):

```bash
./azura "--game_data_root=<game folder>" "--user_data_root=<second saves>" \
  "--cache_root=<second cache>" "--alboria_api_url=http://127.0.0.1:8080" "--user_name=<name>"
```

Both games write their logs to the same `logs` folder, numbered in the order they started. Close
the second game when the test ends: only one game at a time otherwise.

### Windows

The launcher builds for Windows (x86-64) from Linux with `scripts/build-launcher-windows.sh`, into
`dist/windows/`, without a player kit: for a local test of the interface. Releases are built on
Windows itself by the Release workflow (`scripts/release-launcher.sh` in Git Bash), with the
`win-amd64` kit inside, as on the other platforms. On Windows the launcher names the PC it runs on
(processor, memory and graphics cards), builds the game with LLVM's clang and the Build Tools'
headers and libraries (`toolchain.rs` installs both with winget), and starts `azura.exe`. The script
cross-builds with [cargo-xwin](https://github.com/rust-cross/cargo-xwin), which it installs when
missing and which downloads Microsoft's CRT and Windows SDK once (about 1.1 GB, in
`~/.cache/cargo-xwin`), LLVM's `clang-cl`, `llvm-lib` and `llvm-rc`, and rustup's `rust-lld` as
the linker, and makes two files:

- `Azura Launcher_<version>_x64-setup.exe`, the installer (NSIS, set up in `bundle.windows.nsis` of
  `src-tauri/tauri.conf.json`). It installs for the current user, without administrator rights,
  with a Start menu entry, and registers the launcher in Windows' installed apps, from where its
  uninstaller removes it. The uninstaller offers to delete the launcher's data as well
  (`%APPDATA%\com.gears3azura.launcher`: settings, runtime, builds; and the interface's cache in
  `%LOCALAPPDATA%\com.gears3azura.launcher`); the saves, in
  `Documents\Games Saves\Gears3-Azura`, are never touched. It is offered in the interface's
  languages that Tauri's installer is translated to, and in English otherwise;
- `azura-launcher.exe`, the launcher alone, to run without installing.

Both need only what Windows 10 and 11 bring (WebView2 included; the installer gets it when
missing). They are not signed, so SmartScreen warns the first time. Released launchers update
themselves through the installer, which the updater runs.

The interface also opens in any browser, which is handy for quick design changes:

```bash
python3 -m http.server 5180 --directory src
```

## Updates and releases

Installed launchers update themselves with Tauri's updater. On start-up the launcher reads
`latest.json` from `https://updates.alboria.org/launcher-updates/`; when it lists a
newer version, the sidebar offers it, and installing downloads the archive, checks its signature
against `plugins.updater.pubkey` in `src-tauri/tauri.conf.json` and restarts into it. Each launcher
carries the player kit of its platform, so a new launcher is also how fixes to the game reach
players: once it has updated, it rebuilds or relinks the runtime from the new kit.

There are two channels (`alboria-notes:release-channels.md`):

- **release**, what every player gets: versions `x.y.z`, in `launcher-updates/latest.json`;
- **testing**, builds of the next release for invited testers only: versions `x.y.z-test.N`, in
  `launcher-updates/testing/latest.json`. Semver puts `0.7.5-test.3` above `0.7.4` and below
  `0.7.5`, so a tester's launcher moves on to `0.7.5` by itself once it is released. A test build
  shows the coming release's `CHANGELOG.md` section (`## 0.7.5`) as its notes: the changelog has
  no section per test build.

An Alboria account with the tester flag sees a Testing builds setting in Account
(`testing_builds` in `launcher.toml`, with the flag the service last sent as `tester`); with it on,
the launcher also reads the testing manifest and takes the higher version. With it off, or once the
account loses the flag, a test build goes back to the latest release, even a lower one.
`src-tauri/src/update_channel.rs` makes that choice with no Tauri code, so other Alboria launchers
can copy it with its tests; `updater.rs` reads the manifests and installs the update the check
found.

Both are published to Alboria's download host, `updates.alboria.org`: a Cloudflare R2 bucket,
`azura-updates`, public only through that domain (`scripts/release-common.sh`, and the updater
endpoint in `tauri.conf.json`). Each version's files go under `launcher-v<version>/` (a test
build's too: `launcher-v0.7.5-test.2/`), the newest release's installers again under `latest/`
with fixed names (the website's download links), and each channel's `latest.json` under
`launcher-updates/`. Launchers older than 0.6.9 read the release `latest.json` from the release
`launcher-updates` of the GitHub repository `Alboria-Studio/azura-releases` (they ask for it at its
former address, `Carolux97/azura-releases`, which GitHub redirects), which keeps only that file (no
downloads, it points at `updates.alboria.org`); the Release workflow updates it too. Test builds
never go to `latest/` or to that GitHub release.

This repository builds the launchers (`scripts/release-launcher.sh`); building kits, pinning them
and publishing launchers to a channel are the reusable workflows of
[Alboria-Studio/release-tools](https://github.com/Alboria-Studio/release-tools), which this
repository's workflows call at a fixed commit with Azura's names (runtime `Alboria-Studio/Azura`,
archives `azura-kit-<platform>.tar.gz`, the paths above). A change to release-tools reaches Azura
only when these workflows move to a newer commit of it (Updating the pinned actions, below).

### How a release happens

A fix to the game (the runtime) reaches players in a new kit, and a kit reaches them in a new
launcher version. The kit a release bundles is pinned in `kit.toml` (its version, its revision and
each platform's SHA-256), and `scripts/fetch-kit.sh` downloads it and checks its hash.

1. **Release branch.** `release-<version>` with the version bumped in `src-tauri/tauri.conf.json`,
   `package.json` and `src-tauri/Cargo.toml`, and its section in `CHANGELOG.md` (what the version
   brings, as players see it), and a pull request into main. The section is the update's notes,
   and the launcher shows it once in Play after it is installed or updated
   (`src-tauri/src/release_notes.rs`; the player's dismissal is `seen_release_notes` in
   `launcher.toml`). A release without it fails, and so does the Rust test that reads the current
   version's notes.
2. **Test builds** (optional, when testers have something to check): run **Publish test build**
   (Actions, Publish test build, Run workflow) on `release-<version>`. Its launchers are
   `<version>-test.N`, N one more than the highest test build of `<version>` already published
   (every test build gets a new one, and the run fails once `<version>` is released). Its kit is
   the one of the runtime's `release-<version>` (or the runtime ref given to it): built and
   published as the test kit `<version>-test.M` when that commit has no kit yet, or reused when it
   has one (a test build that changes only the launcher), so launcher `0.7.5-test.3` may bundle
   kit `0.7.5-test.2`. It builds the three launchers with that version and kit, signs them, and
   publishes them to the testing channel with the kit's record, `launcher-v<version>/kit.toml`
   (`scripts/kit-record.sh`: what Pin kit would write for that kit). The version is
   set only in the build machines' checkouts (`scripts/set-launcher-version.sh`) and the kit is
   read from its published version file (`scripts/fetch-kit.sh --version`), so the branch keeps
   its version and its `kit.toml`. A fix that does not pass goes into the runtime's release branch
   (or the launcher's), and the next test build follows.
3. **Pin the kit** with **Pin kit** on `release-<version>`, which writes the kit into `kit.toml`
   and pushes, so the pull request's checks build the launchers with it:
   - **promotion**: with "Test build" set to the launcher build that passed (such as
     `0.7.5-test.3`), it pins the kit that build recorded, without building anything. The release
     ships the kit its testers tried, whatever its version (a test build may have reused an older
     kit), and the launcher stays `0.7.5`. "Kit version" pins a published kit of this release by
     its own version instead (one of the two, never both, nor with "New kit");
   - with nothing set, when the kit in the branch's `kit.toml` differs from main's (its lines,
     not its comment header), it was pinned for this
     release (its own kit, a promoted test kit, or an older kit promoted through a test build), and
     it pins that same kit version again (checking its hashes and rewriting `kit.toml` from its
     published version file) without building anything;
   - with nothing set and `kit.toml` still naming main's kit (the previous release's),
     it pins the release's latest published kit (test kits are not looked at), or, when there is
     none, builds the release's kit from the runtime's main (`<version>`, then `<version>-2`,
     `-3`... for later attempts) and pins it; with "New kit" on, it always builds another attempt
     from main;
   - a `kit-published` repository event (`client_payload.version`) pins that published kit on its
     release branch.
4. **Merge the release.** When its pull request is merged, the Release workflow
   (`.github/workflows/release.yml`) sees a version that is not released yet and:
   1. downloads the player kit `kit.toml` pins for each platform and checks its hash
      (`scripts/fetch-kit.sh`);
   2. builds the launcher on macOS (the `.dmg`, and the `.app.tar.gz` the updater downloads), on
      Linux (the AppImage, which is both) and on Windows (the installer), each with its kit inside
      (`scripts/release-launcher.sh`);
   3. signs them for the updater in a job of its own (`scripts/sign-launcher.sh`), with the
      platforms' `latest.json` entries;
   4. publishes them to the release channel (release-tools): `launcher-v<version>/` with the
      `kit.toml` they were built with as the version's kit record, and `latest/`, then the
      `latest.json` that lists every platform to `launcher-updates/` there and on the legacy
      GitHub release.

   Testers get the release like everyone else.

Other pushes to main do not start the Release workflow. To check the whole pipeline without
publishing, run it by hand (Actions, Release, Run workflow) with "Publish" off; with it on, it
publishes a version that is not released yet, or adds the platforms of that run to a released one,
which is also how to run a failed release again. Pull requests that change the pipeline or
`kit.toml` build the launchers without signing or publishing them.

The workflows fail with a clear message when the three versions disagree, when the branch carries
anything but a release version (`x.y.z`), or when the version has no `CHANGELOG.md` section.

### Keys and secrets

Releases are signed with a key that never enters the repository. It was created once with
`npx tauri signer generate -w ~/.tauri/azura-launcher.key` (it asks for a password); its public half
is `plugins.updater.pubkey`. Test builds are signed with the same key. Keep both the file and the
password in your password manager: losing either means installed launchers can never be updated
again.

Only the Sign job of the Release and Publish test build workflows gets the key. A build runs the
code of every crate it compiles and of the bundler's tools, and all of it can read the build's
environment, so `scripts/release-launcher.sh` refuses to run with the key; Tauri makes no update
archive without one, so the script gives it a key made for that build and thrown away. The Sign job
downloads what the builds left, accepts only the files a launcher has, runs none of them, and signs
them with Tauri's command line at the version and hash of `package-lock.json`. The signature is
apart from the file, so the installers do not change. It then checks each signature with
`plugins.updater.pubkey`, as an installed launcher does, and stops the release when one fails. The
release builds use no cache of compiled code or of installed packages, only one of downloads that
`scripts/build-upscaler.sh` checks against their SHA-256.

The workflows need six repository secrets:

- `TAURI_SIGNING_PRIVATE_KEY`: the contents of `~/.tauri/azura-launcher.key`;
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: its password;
- `R2_ACCESS_KEY_ID` and `R2_SECRET_ACCESS_KEY`: an R2 API token (Cloudflare, R2, Manage API
  tokens) with Object Read & Write on the bucket `azura-updates` only;
- `RELEASES_TOKEN`: a fine-grained personal access token with access to `Alboria-Studio/azura-releases`
  only and Contents set to read and write, for the legacy copy of `latest.json`;
- `AZURA_RELEASE_TOKEN`: a fine-grained personal access token with Contents set to read and write
  on `Alboria-Studio/Azura` and this repository only, for Pin kit and Publish test build (to clone
  the runtime, tag its kit commits, keep each kit's symbols in a draft release of it and push the pin;
  `alboria-notes:release-kits.md`).

### Updating the pinned actions

Every action and image the workflows use is pinned to a full commit (or digest), with its version
in a comment: a tag can be moved to other code, a commit cannot. `npm test` fails on one that is not
(`scripts/check-action-pins.sh`, the same file as in release-tools). To move one to a newer release:

```bash
gh api repos/actions/checkout/releases/latest -q .tag_name              # the newest release
gh api repos/actions/checkout/commits/v7.0.1 -q .sha                    # its commit
gh api repos/actions/checkout/compare/main...<commit> -q .status        # identical or behind
scripts/check-action-pins.sh
```

Put the commit and the version in every workflow that uses the action. Read what changed first (the
repository's releases and the comparison between the two commits); a release only a few days old
can wait, since a stolen one is usually found in that time. The third command compares with the
action's default branch: `identical` or `behind` means the commit is part of it, while anything else
may be a commit of somebody's fork, which GitHub also serves under the original's name.

- `dtolnay/rust-toolchain` has no releases: take a commit of its `master` (others are deleted in
  time), with its date in the comment, and keep `toolchain: stable`, which its branches imply.
- `astral-sh/setup-uv` installs the uv its `version` names, checked against `checksum`: the SHA-256
  of `uv-aarch64-apple-darwin.tar.gz`, which each uv release lists. Change the three together.
- release-tools is called at the commit of one of its releases, and `tools_ref` is that same commit,
  in all three workflows (`gh api repos/Alboria-Studio/release-tools/commits/<tag> -q .sha`).
- The kits' toolchain image is pinned by digest (`docker buildx imagetools inspect <image>:<tag>`
  prints it): a new image needs its digest here.

### macOS without an Apple Developer ID

The app is signed ad hoc (`bundle.macOS.signingIdentity` is `-`), not with an Apple Developer ID,
and it is not notarized, so macOS blocks the first launch of a downloaded copy. The player opens it
once from System Settings, Privacy & Security, "Open Anyway" (Control-click, Open no longer works
since macOS 15). With a Developer ID, the same build signs and notarizes when Tauri finds Apple's
credentials in the environment (`APPLE_CERTIFICATE`, `APPLE_ID` and the rest), with no other change.

### Releasing by hand

The build script runs on a Mac or a Linux machine with the platform's kit (`scripts/fetch-kit.sh`)
and without the signing key, which only the second script gets:

```bash
scripts/fetch-kit.sh
scripts/release-launcher.sh
TAURI_SIGNING_PRIVATE_KEY=~/.tauri/azura-launcher.key TAURI_SIGNING_PRIVATE_KEY_PASSWORD=... scripts/sign-launcher.sh <version>
```

They leave the launcher in `dist/<version>/`. Publishing is release-tools' `scripts/publish-launcher.sh publish
<version> dist/<version> --manifest-prefix launcher-updates` (with `DOWNLOADS_URL`, `R2_BUCKET`,
`R2_ENDPOINT` and the R2 credentials in the environment, as its header says), but a release by hand
carries only the platform it was built on, so the other platforms' launchers are not offered it;
the workflows are the normal way.

## App icon

The app icon is drawn in `src-tauri/icons/app-icon.svg`; regenerate every size with
`npx tauri icon src-tauri/icons/app-icon.svg -o src-tauri/icons` (then delete the `android` and
`ios` folders it also creates). The development launcher's icon is `app-icon-dev.svg`, the same
with a DEV band, generated the same way into `src-tauri/icons/dev`.

## License

Source-available under the [PolyForm Strict License 1.0.0](LICENSE). Copyright 2026
Alboria. The names and artwork are reserved ([TRADEMARKS.md](TRADEMARKS.md));
third-party code keeps its own licenses ([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)). Gears of
War is a trademark of Microsoft; this project is not affiliated with or endorsed by Microsoft, Epic
Games or The Coalition.

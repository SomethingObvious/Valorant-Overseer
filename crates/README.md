# The Window

`overseer.exe` is Valorant Overseer's window, a Rust program. It draws the
board the Python backend sends over the local bridge, with Riot's own art
built into the binary. The overlay puts the board over the game without taking
a click, and the tray icon brings the window back from it. Closing the window
quits.

The setup wizard, `overseer-setup.exe`, is built here too. It asks which region
you play in, then runs `scripts/install.ps1` with the log on screen, so there
is only one installer to keep right.

A release also ships it as `Valorant-Overseer-Setup.exe`, with the release zip
appended to the exe. That copy finds the zip on itself (`payload.rs`), unpacks
it into `%LOCALAPPDATA%\Programs\Valorant Overseer` with Windows' own
`tar.exe` and then runs the same `install.ps1`, so a player downloads one file
and never picks a folder.

## How It Fits Together

There are five crates. `overseer-core` is the data layer, with a client for
`backend/ws_server.py` on its own thread and the board and profile types,
named the way `backend/` names them. `overseer-ui` is the design system the
window and the wizard share, with the fonts and Riot's art. `overseer-app` is
the window and `overseer-setup` is the wizard.

`overseer-native` plays a lineup's clip with Windows' media engine in a child
of the window, decoded by the low-power GPU's video hardware, because ffmpeg
and a redraw a frame took most of a core. The engine runs in a second copy of
the exe started with `--video`, which ends on leaving Lineups, since the
memory its drivers take only comes back when the process that loaded them
ends. ffmpeg is left for files Windows cannot play.

The window is a client of the Python backend. It reads the port and the
per-launch token from `.overseer/bridge.json` and connects to the bridge on
127.0.0.1. It sends no `Origin` header, since the bridge closes any connection
that has one. When the backend goes away it reconnects, waiting half a second
at first and doubling up to ten. The window starts that backend itself,
hidden, as `backend\run.py --prod --parent <pid>` under the install's `.venv`,
and the backend exits when the window does. With no `.venv` it waits for a
backend to appear.

It finds the install by walking up from its own exe to the first directory
with a `.overseer` in it, which is the install directory once shipped and the
repository root in a checkout. `OVERSEER_ROOT` overrides that, so a checkout
can run while an installed copy is on the machine too. Only one window runs at
a time, because a second launch finds the first on 127.0.0.1:47873, brings it
to the front and exits. Settings go in `.overseer/app.json` and notes in
`.overseer/notes.json`, both plain JSON you can fix or delete by hand.

## Building and Running

You need rustup and the MSVC build tools. `rust-toolchain.toml` pins Rust
1.98.0 for `x86_64-pc-windows-msvc`, and rustup fetches it on the first build.
Run `install.bat` once before any of this, so there is a `.venv` for the
window's backend. Cargo runs from `crates`, where the workspace is.

```powershell
cd crates
cargo build --release                         # target\release\overseer.exe and overseer-setup.exe
..\install.bat                                # setup copies both to the install root and makes the shortcuts
cargo run -p overseer-app                     # the window from the checkout, starting its own backend
python ..\backend\run.py --window             # the window, with a backend that run.py starts and watches
target\release\overseer.exe --probe | Out-Host
target\release\overseer-setup.exe --silent --profile both --region na | Out-Host
```

`--probe` prints the install root, the path to `bridge.json` and whether that
file is there, and exits without opening a window. The pipe matters, because
both programs are Windows GUI programs and PowerShell only waits for one and
shows its output when the output goes somewhere. The window prints the GPU
adapter it got the same way when it starts. `--silent` runs setup with no
window. `--profile` takes `app`, `cli` or `both` and defaults to `app`, and
`--region` takes `na`, `eu`, `ap`, `kr`, `latam` or `br` and defaults to `na`.

Setup only copies a build that is newer than the one already in the install
root, and it closes a running window first, since an open window holds its
file.

## What It Won't Do

Nothing that acts on the game, at any point. No instalock, no dodging, no
queue automation, no input injection, no reading another process's memory.
The overlay is an ordinary always-on-top window with no hooks and no graphics
injection. It shows over VALORANT's default borderless mode, and nothing can
draw over exclusive fullscreen. The Ctrl+Alt+O hotkey that switches it is
plain `RegisterHotKey`, the API every screenshot tool uses. The window doesn't
go online either. Its art is in the binary, and the only connections it makes
are to the bridge and, at start-up, to an earlier copy of itself, both on
127.0.0.1. This is the rule the whole project is built around, and the window
doesn't relax it.

## Staying Out of the Game's Way

The window asks wgpu for the low power adapter, which on a laptop with two
GPUs is the integrated one, so VALORANT keeps the discrete one. It is only a
request, so a machine with one GPU gets that one.

It only asks DX12 at first, since asking every backend starts the Vulkan and
OpenGL drivers as well. When that fails it tries every backend, then plain
OpenGL through glow, which old GPUs like a Sandy Bridge laptop's can still
run, and then Windows' software renderer.

That renderer starts a thread for every core it can see, and they spend more
time waiting on each other than drawing. A board update cost it about 35
core-seconds across sixteen cores and 3.4 on one. A window about to draw in it
therefore keeps itself to one core, drops to below normal priority and holds
the efficient tier whatever the setting. Programs it starts, like Explorer or
the clip tools' installer, get every core and normal priority back.

Every window asks wgpu for small memory blocks and room for 16,384 textures,
where the default is a million. On an integrated GPU that memory comes out of
the machine's own RAM, and together these took a 2560 by 1528 window from
about 400 MB to 175 MB. Maximized on a 4K screen it took about 290 MB, as its
frame buffers grow with the window. `WGPU_BACKEND` still picks a backend by
hand.

egui repaints only when the bridge, the hotkey, the tray or a running
animation asks it to, so a window nobody touches draws nothing. Quality is
auto, efficient or rich, on the settings screen. Efficient is the same board
with no movement and no shader, and its clocks count in minutes, so a still
window draws once a minute. Auto starts rich and drops to efficient, and says
so, once three frames in a row take longer than 1/45 of a second to build. It
ignores the first second and a half, when the font atlas, the shader and the
swapchain are still loading, and it tries rich again after 600 good frames.

## Tests

`cargo test --workspace` renders every layout of the window and every step of
the wizard offscreen through wgpu and compares each one with a PNG in that
crate's `tests/snapshots`. The window's pinned pictures all come from one
test, so their wgpu devices never run in parallel, because two at once crash
some drivers with an access violation. After changing the look, run the tests
with `UPDATE_SNAPSHOTS=1` set and look at every new PNG before committing.

`src/perf.rs` in `overseer-app` is the performance budget, as tests that count
work and not time, because a timing assertion measures whatever else the
machine is busy with. A window left alone has to stop asking for frames, a
full ten player board has to draw at most 330 shapes and at least half that,
and the overlay has to be exactly as tall as it was placed for.

To look at lobbies built to break the layout, set `STRESS_OUT` to a folder and
run `cargo test -p overseer-app stress -- --ignored`. Those images are for
looking at 1:1 after a change, and nothing compares them against anything.
With `OVERSEER_TRACE_FRAMES` set, the window prints what each frame cost
and the size and scale it drew at.

## The Lint Stack

`scripts\lint.ps1` checks the Rust half in the same run as everything else. It
runs `cargo fmt --check`, clippy over every target, the tests and snapshots,
`cargo doc` for the rustdoc lints, and `cargo deny` for advisories, bans,
licences and sources. A missing `cargo` or `cargo-deny` fails the gate.
Install cargo-deny with `cargo install cargo-deny`.

`rust-toolchain.toml` pins the toolchain, so a lint never appears or
disappears without anybody changing a line. `unsafe_code` is forbidden, so no
`#[allow]` can switch it back on. The one exception is `overseer-native`,
whose Media Foundation, Direct3D and window calls are C APIs that are all
`unsafe`. It carries its own copy of the lint table with `unsafe_code` allowed
and `undocumented_unsafe_blocks` denied, so every block says why it holds.

`missing_docs` and the rustdoc lints are denied, and so are clippy's
`pedantic`, `nursery` and `cargo` groups and a set of `restriction` lints like
`unwrap_used` and `indexing_slicing`, which stop one bad value from taking the
app down mid-match. `allow_attributes` is denied as well, which bans inline
suppressions. The few relaxations are at the bottom of `crates/Cargo.toml`,
each with its reason.

The Rust configs (`clippy.toml`, `rustfmt.toml`, `deny.toml` and
`rust-toolchain.toml`) sit in `crates` beside the workspace `Cargo.toml` that
holds the lint levels. `lint.ps1` fails on any of them anywhere else, since a
lint config lower down is a suppression nobody reads.

## Why egui and Not a Web View

The window is egui and eframe on wgpu, which keeps it to one language and one
binary. Tauri with a React front end is the obvious other choice, and effects
are easier in CSS. It would mean three languages, two build systems and two
lint gates where this has one of each, and a hand-written boundary between
Rust and JavaScript on top of the one with the backend. A web view also adds a
WebView2 process to the memory floor and its start-up to the cold start, and
eframe lets the app decide which GPU draws it.

`egui_kittest` renders the real UI offscreen and compares it with a picture,
so the look is a test that fails when it changes. The cost is that visual work
is slower in a painter than in CSS, and there is no HTML to fall back on when
something proves awkward.

## The Python Backend Stays for Now

`backend/` is about 10,000 lines, and its value is in the parts nobody sees:
the 429 handling, the caches keyed on match ids, the queue preference order in
`_fresh_mids`, the throttles that keep this read-only and unbannable.
Rewriting that in one go is where a ban comes from. The window only reaches
the backend through `overseer-core`, so native reads can replace the bridge
one endpoint at a time. Each port is meant to land with a differential test
that runs Rust and Python against the same live client and asserts identical
output, with Python as the oracle. The order is cheapest and safest first:
lockfile and entitlements, presences and game state, the board with ranks and
levels, then history and career. When the last one lands, the bridge goes,
and the window needs no Python after that.

Setup lists the app in Settings > Apps, and the Uninstall button there runs
`scripts/uninstall.ps1`. It closes the app and removes the shortcuts, the
entry, what the app keeps in AppData and the install. It deletes only what a
release puts in the folder and never follows a junction out of it. With the
folder already deleted or moved, the same button clears what it left in
Windows. Notes, lineups, settings and match data stay unless the player says
otherwise, so installing again picks them back up. On a copy of the source it
removes only the shortcuts and the entry.

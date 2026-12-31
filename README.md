# Sprites

Sprites puts little pixel characters on your Windows desktop. Drop Pip on a title bar and slide the window out from under him. He'll fall, land on the next window and carry on exploring.

**[Windows x64 downloads and release notes](https://github.com/caustik/sprites/releases)** · [Run from source](#running-from-source)

![A window slides out from under Pip. He lands on another fox, who jumps and tosses him back onto the window. Wisp brings him a star.](docs/Encore.gif)

Created by [Aaron (caustik)](https://github.com/caustik) and released by [APU Software, LLC](https://apu.software/).

## First run

Download the `.exe` installer from **Assets** on the latest release.

Run the installer to add Sprites to your Start menu. Setup installs it for your account in `%LOCALAPPDATA%\Programs\Sprites`.

On your first install, **Join the public Sprites network** starts checked. Anyone online can [throw Pip and friends onto your desktop](#connected-desktops). Your own sprite files stay on this PC. Clear the box before clicking **Install** to stay offline. **Start Sprites when I sign in** is a separate option and starts unchecked.

For an update, exit Sprites using the tray fox, then run the new installer. Setup shows your saved network choice. If your version never saved one, the box starts unchecked. Your other settings, collections and [File Explorer options](#file-explorer-settings) stay in place. If Windows is using the preview DLL, close Explorer windows showing sprite packs. Signing out and back in can release the DLL if it stays loaded.

To remove Sprites, use **Settings → Apps → Installed apps**. Removal clears this copy's startup entry, shortcut and Explorer integrations. Your settings and local packs stay on disk.

### Running from source

Use stable Rust with the MSVC toolchain, the Visual Studio C++ build tools and a Windows SDK. Run these commands from the repository root.

```console
cargo build --locked --release
.\target\release\sprites.exe
```

Pip arrives on his own. Click the fox by the clock and choose **Browse collections…** to meet the [rest of the cast](#meet-the-cast). Drag a preview onto the desktop. Choose **Exit Sprites** from the tray to close everyone at once.

For a [four-character demo](#meet-the-cast), start with `.\target\release\sprites.exe --demo`.

The [example packs](examples/README.md) are built into `sprites.exe`. For File Explorer settings, keep `sprites-shell.exe` and `sprites_thumbnails.dll` beside it. Building and launching Sprites leaves your file associations alone.

If you copy the default x64 build to another PC, make sure it has the Visual C++ runtime (`VCRUNTIME140.dll`).

## Playing with Pip

Click Pip to take control. He pauses roaming until you click away or switch to another app. Other sprites keep going. Use `--no-roam` for a quiet arrival or turn off **Auto move** in the tray for everyone.

| Keys | What happens |
| --- | --- |
| ← / A and → / D | Walk or steer in flight |
| ↑ / W | Rise while held |
| Space | Jump once from a surface |
| ↓ / S | Drop through one ledge per press. Hold to descend faster |

A direction key or Space lets you pass through the sides of windows. Flying characters steer in all four directions. Pinned characters stay put. After your computer wakes, press a movement key again to keep steering.

Grab Pip with the left mouse button. Flick and release to throw, or pause before releasing to drop straight down. Double-click to say goodbye with a little heart. The app exits after the last character or effect finishes.

Lower a window quickly and Pip falls, then lands on it again. Raise it and the top edge lifts him. Covered ledges disappear, and maximized windows cover other ledges without adding new ones.

Pip can cross shared monitor edges. If you disconnect a display, even pinned or paused characters come back onto the remaining screens. Transparent pixels let clicks through.

Characters land on each other's visible outlines. Try dropping a fox partly over another fox's shoulder or walking out from under a stack. A throw can transfer momentum to another character. A character with `isCollector` picks up a character marked `isItem`. The `disableSpriteCollide` flag makes a pack pass through the others.

## The tray fox

Click or right-click the fox in the Windows notification area. If you don't see it by the clock, check the hidden icons.

- **Pause all** freezes the scene. The tray fox closes his eyes. You can still drag characters into place, change their settings or add more. **Resume all** picks up where you left off.
- **Auto move** lets sprites wander on their own. Turn it off to let them settle. They still animate, fall, collide and respond to the keyboard. Try sliding a window out from under Pip. Turning it back on respects each character's **Roam** setting, including anyone who arrived while it was off.
- **Always on top** keeps sprites above ordinary windows. Turn it off to let other windows cover them. You can bring everyone back with the same switch.
- **Sprite limit** sets how many characters can join you. Lowering the limit keeps everyone already here. You can add more once there's room. Short farewell effects can still play.
- **Gravity** and **Screen edges** apply to everyone, including new arrivals.
- **Add Pip** drops in another fox. **Open packs…** lets you select one or more local `.spr` or `.spi` files.
- **Network** lets you [connect desktops](#connected-desktops) or go offline. Sprites remembers your choice.
- **File Explorer…** opens [settings for opening packs, thumbnails and file icons](#file-explorer-settings).
- **Exit Sprites** closes the whole cast and removes the tray icon.

Sprites remembers **Auto move** and **Always on top**, both on by default. It also remembers your **Sprite limit**, which starts at the maximum of 128.

### Connected desktops

If you're offline, choose **Network → Online** from the tray to join the public Sprites network. Anyone on the network can be your neighbour. The count includes you. Once the tray says **2 online**, throw Pip off either side. He can land on the other desktop, and someone there can throw him back. With just one desktop online, he wraps around your own screen.

![Five connected desktops. Pip flies across the middle screen and back while Wisp travels up and down.](docs/Connected.gif)

Throws are one-way. Once Pip leaves, the other desktop decides whether to let him in. A closed edge, a full cast or a dropped connection can cost you a sprite. You can always invite another from the [library](#sprite-library).

**Network → Offline** disconnects you and leaves visitors where they landed. If your connection drops, Sprites keeps playing locally and tries to reconnect. Setup and the tray share the same choice. If you run Sprites directly with no saved choice, it starts offline.

Only Pip, Glint and Wisp from **Pip & friends** can visit. The public relay at `wss://relay.sprites.apu.software/v2` receives the character's identity and [motion and animation data](src/motion/scene/flight.rs). Files, input and window layouts stay on your computer. If everyone is away, the tray fox stays put.

To use a different server, start Sprites with a [local address](#local-relay) or a [secure WebSocket URL](#hosted-relay). The tray shows **Local relay** or **Hosted relay** instead of **Online** for that session. Disconnecting and rejoining uses the same server. Using `--relay` leaves your public network preference alone.

Connecting temporarily opens the sides if you normally use **Bounce**. Going offline restores your previous edges. An edge setting you choose yourself sticks. Choose **Wrap all edges** to throw up or down too. Choosing **Bounce** takes you offline. Launching with `--edges bounce` skips the automatic public connection for that session only.

If the gap between a window and the edge of the desktop is too narrow for Pip, he slips past that window edge on arrival. The same rule applies when he wraps around your own screen.

### Sprite library

Choose **Browse collections…** from the tray. Click a card to invite that character, or drag the animated preview out of the library and let go where you want them to appear. Try releasing Pip just above the title bar. He can land on the library and fall when you slide it out from under him. To cancel a drag, press **Escape** or release inside the library.

The library stays open so you can invite a few more. All 19 characters in **Pip & friends** stay available even if you move or remove every local folder.

Drag local files or folders from Explorer anywhere onto the library. A folder becomes a remembered collection. Dropping it again selects the same collection. A group of `.spr` and `.spi` files opens together on the desktop without adding their parent folders. You can mix folders and files in one drop. This works without installing the thumbnail provider.

Large groups spread out in rows, using more of the screen and smaller gaps as needed. If the artwork still won't fit, the rows overlap. Every character keeps its original pixels.

Select **All sprites** or a collection in the sidebar. Type part of a name to narrow the results. Each card shows its collection so you can tell characters with the same name apart. **Ctrl+F** returns to search. Press **Enter** there to invite the first visible match.

Scroll with the mouse wheel, the vertical scrollbar or **Page Up** and **Page Down**. Press **Down** from search to move into the grid. Use the arrow keys to move between cards, **Home** or **End** to jump to either end, and **Enter** to invite the focused character.

Right-click a card to see it in **Single view**. Large characters may extend beyond a grid card. Single view makes room for them at their original pixel size, up to the available desktop space. Scroll to browse one character at a time. **Escape** returns to the grid, clears a search or closes the library.

Use **Add folder** for each local collection you want to keep. Sprites remembers the folders and checks their subfolders for playable `.spr` packs in the background. Select the skipped count to see any problems. Choose a folder and **Refresh** after adding or repairing packs. **Forget folder** removes the collection from the library. Your files and everyone already on the desktop stay put.

### Unexpected visitors

**Surprise me** invites one guest. Each ready collection gets a turn in a shuffled order, so Pip and friends still drop by even if you add hundreds of characters. Within a collection, everyone gets a turn before the next round. Use **Surprise me** in the library to pick from a particular collection or at random from the current search results.

Automatic visits are off by default. Open **Automatic visits** in the tray and choose an interval of 5 minutes, 15 minutes, 1 hour or 4 hours. Sprites remembers your choice. The first guest comes after one full interval. **Pause all** freezes the countdown. Visits are skipped while a full-screen app is in front or the sprite limit is reached. Missed visits never pile up after sleep.

For a quick preview, start a fresh session with `.\target\release\sprites.exe --visit-seconds 2 --duration-ms 15000`. Use `--visit-seconds 0` for a quiet session. Neither option changes your saved interval.

## Right-click controls

- **Sprite info…** shows the character's collection, definition file, pixel dimensions and credits. The window stays open while the characters play. You can select and copy the file path or credits.
- **Roam** chooses whether this character can wander when **Auto move** is on. Turn off **Physics** to pin a sprite wherever you place it.
- **Duplicate** adds one copy. You can also make five or ten if the whole group fits under your sprite limit.
- **Say goodbye** plays the final animation and effects. **Remove this sprite** closes just that character immediately.
- **Remove this type** closes every copy from the same definition immediately. The count includes the one you clicked. It works across separate launches and duplicates. A different file with the same name stays put, as does the built-in Pip when you remove copies of a local `Pip.spr`.
- **Close all sprites** ends the session. Removing sprites leaves your files and collections alone.

Right-clicking any character also gives you the pause, gravity and edge controls. The scene pauses while a menu or file picker is open. Sprites hide over a foreground full-screen window and return when it leaves that screen.

### Where a sprite came from

A character invited from the library remembers the collection you chose, even if you later forget that folder. For a file opened directly, **Sprite info** shows the most specific matching library folder or **Local file**. Spawned characters have their own definition files and credits.

When the pack lists websites, **Open credit link…** lets you choose an address to open in your default browser. Sprites doesn't visit sites when it loads a pack or displays the credits.

## Gravity and screen edges

The defaults are downward gravity and bouncing edges. Connecting to the network temporarily opens the sides. Choosing a setting in either menu saves it in `%LOCALAPPDATA%\Sprites\settings.json` for the next launch. Pause and individual character controls last only for the current session.

Launch options temporarily override the saved choices. For example, try `--gravity mouse` and change just **Screen edges** in the tray. The next session uses your previous gravity and your new edges.

| Setting | Launch option | What happens |
| --- | --- | --- |
| On | `--gravity on` | Characters fall, rebound and settle. Flyers can hover. |
| Off | `--gravity off` | A gentle release leaves Pip floating. A flick sends him coasting. |
| Toward mouse | `--gravity mouse` | Characters swing toward the pointer. Try flicking Pip past it to start an orbit. |
| Bounce | `--edges bounce` | The outer edges keep characters on screen. |
| Wrap sides | `--edges wrap-sides` | Walk off the right edge and come back on the left. The floor and ceiling stay solid. |
| Wrap all edges | `--edges wrap` | Falling out of the bottom brings Pip back at the top. A window can catch him on the way down. |

Try `.\target\release\sprites.exe --demo --gravity off --edges wrap` and toss a fox diagonally. A sprite keeps its speed, direction and keyboard focus as it crosses. Wrapping follows connected displays where the sprite fits.

Mouse gravity pauses roaming on affected characters. Packs with `disableSpriteCollide` ignore the pull. Pinned characters, previews and grabbed sprites stay under your control.

## Meet the cast

The demo brings two foxes, a star named Glint and a flying Wisp. Drag a fox over the star, then release to collect it. Glint turns into a [rising heart](examples/wish.spi). To replay the original encounter, start a fresh session with `--demo --gravity on --edges bounce`.

Open **Browse collections…** to meet [16 more friends](examples/friends/README.md). Try dropping Pip onto Moss, the tortoise. When Moss walks away, Pip falls right off. Double-click a character to see their farewell.

![Pip rides on Moss while Soot naps, Bumble hovers and Rivet marches past.](docs/Neighbours.gif)

## Try a pack

The [pack guide](examples/README.md) shows which files travel together and how to make your own character. To try the examples on disk, run any of these commands from the repository root.

```powershell
.\target\release\sprites.exe examples\pip.spr examples\pip.spr
.\target\release\sprites.exe --duration-ms 3000 --state walk-right examples\pip.spr
.\target\release\sprites.exe examples\wish.spi
```

Run Sprites again while Pip is on the desktop to add another fox. You can also pass one or more local `.spr` or `.spi` paths. Each character gets its own window and joins the existing scene, so characters from separate launches can land on each other and collect items.

The first launch sets gravity, screen edges, the visit interval and the optional time limit. Later launches leave those settings alone. `--no-roam` and `--state` apply to the new arrivals. `--demo` adds the four demo characters.

Relative paths use the launching process's working directory. If a pack fails to load or the group would exceed your sprite limit, the launch fails and adds nobody. The demo needs four free places. Closing the last character or effect ends the session.

## File Explorer settings

Setup keeps the [three build outputs](#running-from-source) together. Click the tray fox and choose **File Explorer…**. Opening the panel leaves your settings alone. Each checkbox takes effect immediately for your Windows account.

- **Offer Sprites in Open with** adds Sprites to the choices for `.spr` and `.spi` files. You decide which app opens them by default.
- **Show thumbnails** displays a pose from the file in larger views.
- **Show per-file icons** displays a pose or portrait in Details and Small icons.

You can turn each option on or off independently. Browse any local folder in Explorer, even if you haven't added it to the Sprite library. Keep each pack's images in the locations named by the file. For example, `pip.spr` looks for `pip.png` beside it.

Before moving the application files, turn off the integrations you enabled. The command-line controls below are also available.

### Open packs from Explorer

To enable **Open with** from PowerShell, run these commands beside `sprites.exe` and `sprites-shell.exe`. This feature works without the thumbnail DLL.

```powershell
.\sprites-shell.exe open-with install
.\sprites-shell.exe status
```

Right-click a local `.spr` or `.spi` file and choose **Open with** → **Sprites**. Try `examples\pip.spr` for a fox or `examples\wish.spi` for a heart that disappears on its own. Select several files to invite them to the same desktop. Windows can send a separate launch for each file, so a broken pack may leave the others running.

Registration leaves the default app alone. For double-clicks, use **Open with** → **Choose another app**, select **Sprites** and choose **Always**. Windows remembers the choice separately for each file type.

Run `.\sprites-shell.exe open-with uninstall` to remove this copy's Open With entry. [Thumbnails and icons](#windows-thumbnails) are independent and optional.

## Development

Use `cargo run` for a quick desktop session or `cargo run -- --demo` for the cast. These commands build just the app. Use the [full build](#running-from-source) for Explorer integration.

The [`sprites-engine` package](engine/Cargo.toml) builds the portable [`sprites` library](src/lib.rs) shared by the app, relay and Explorer. A `Sprite` shares immutable artwork with its players. Each `Player` samples it on a monotonic timeline. A sampled frame keeps its pixels alive even after its character leaves the scene. A `Character` advances motion in fixed steps and selects the pose. A `Scene` keeps a group on one clock and resolves their contacts before presenting frames. Its sample contains premultiplied RGBA pixels and the time until the next animation or motion update.

Two examples render GIFs directly from the simulation without opening desktop windows. Both use new output paths.

- `cargo run --locked --release --example showcase -- <directory> --friends` writes 16 individual animations and four scenes with Pip for the [gallery](examples/friends/README.md). Use an empty directory.
- `cargo run --release --example showcase -- <directory>` writes the [opening animation](docs/Encore.gif) and nine other GIFs into an existing directory. The [showcase](examples/showcase.rs) supplies illustrated windows and scripted input. Copy `Encore.gif` into `docs/` to refresh the animation above. In `Stacks.gif`, Pip tosses a passenger with a jump. In `Wave.gif`, eight Pips jump in turn to catch falling stars.
- `cargo run --release --example throw -- <output.gif>` renders a [single throw](examples/throw.rs).

In `Network.gif`, Pip flies through the city from one desktop to another and Wisp takes the vertical route. The [five-desktop example](examples/showcase/network.rs) connects five scenes with `Network` and prints each crossing. Everything runs in one process. Only the built-in characters loaded with `Original::load` can visit another scene.

On Windows, set `SPRITES_LIBRARY_PREVIEW` to an absolute, empty output directory and run `cargo test --release --bin sprites library_previews` to capture the hidden library at three sizes using only the bundled examples.

Run `cargo test --locked --release --workspace` from the repository root to test the desktop, Explorer integration and [relay](#local-relay). The tests use bundled art, synthetic fixtures and loopback connections. They need no external packs or Explorer registration. When the `CI` environment variable is set, tests ignore `SPRITES_CORPUS` and `SPRITES_LIBRARY_PREVIEW` so a runner cannot inherit a developer's collection or preview folder.

To check your own packs, set `SPRITES_CORPUS` to the absolute path of a local folder for one invocation of `cargo test --release --test corpus -- --nocapture`. The test reads files in place and follows each pose through a loop or its last frame, including fallback artwork. It checks thumbnails, movement and dismissal, then runs a mixed cast across two simulated displays. Error messages can include local paths. Check the log before sharing it.

Use `cargo test --release --test scene a_full_cast -- --nocapture` for the 128-character stress test with bundled art. Set `SPRITES_SOAK=1` for that invocation to run one simulated hour with repeated display changes, moving windows and keyboard input. Both runs time the simulation and frame sampling, excluding window rendering.

With the same setting, `cargo test --release --test lifecycle repeated_loads -- --nocapture` reloads Pip 4,096 times in one scene. Each cycle dismisses five copies and checks that Sprites releases their artwork and the hearts they leave behind.

### Local relay

To connect two Windows sessions, start the relay once from the repository root.

```console
cargo run --locked --release -p sprites-relay -- --listen 127.0.0.1:7171
```

Start `sprites.exe --relay 127.0.0.1:7171` on each desktop. The flag also accepts the relay's printed loopback address for a different port. Each instance needs its own Win32 desktop. Opening Sprites twice on the same desktop normally adds characters to the running app. Exit Sprites before changing servers.

Without `--listen`, the server uses `127.0.0.1` and the port in `PORT`, defaulting to `7171`. Setting `PORT` alone keeps the server on this computer.

Choose **Network → Local relay** to rejoin after going offline. If the server stops, the tray shows **waiting for relay** until it comes back or you choose **Offline**.

### Hosted relay

Start a fresh Sprites session on each computer. Replace `relay.example` with the hostname of a relay you trust.

```console
sprites.exe --relay wss://relay.example/v2
```

Everyone on that relay joins the same ring. The client checks the server's certificate and hostname using the operating system's trust store. Only a numeric loopback address and port can use an unencrypted connection.

#### Running on Heroku

Use a separate [Cedar container app](https://devcenter.heroku.com/articles/container-registry-and-runtime) with this repository as its build root. [heroku.yml](heroku.yml) builds the [Dockerfile](Dockerfile) and runs `sprites-relay --hosted`. Run **one web dyno**. Each process maintains its own ring, so adding dynos would split the desktops.

The hosted process listens on `0.0.0.0:$PORT` behind the [Heroku router](https://devcenter.heroku.com/articles/http-routing). Keep the listener private. The router terminates TLS. The relay checks for a single `X-Forwarded-Proto: https` on upgrades to `/v2` and rejects browser origins. The header alone cannot authenticate a proxy. A `GET /health` request returns HTTP 200 without joining the ring or revealing who is online.

To check the image locally, run these commands from the repository root. The port is published only on loopback.

```console
docker build -t sprites-relay .
docker run --rm -p 127.0.0.1:7171:7171 -e PORT=7171 sprites-relay
```

From another terminal, run `curl -i http://127.0.0.1:7171/health`. The [relay tests](relay/src/tests.rs) exercise the secure connection with a temporary TLS router and certificate on loopback. To build them directly on Debian, install `pkg-config` and `libssl-dev` alongside Rust.

On [shutdown](https://devcenter.heroku.com/articles/dyno-shutdown-behavior), the relay stops admitting desktops and allows up to five seconds to send queued flights. Clients reconnect automatically. A reconnect never replays a throw.

### Connections and throws

The relay has no fixed desktop count or connection rate. Capacity depends on the host and the workload. Each handshake has five seconds to finish. Every 15 seconds each end checks that the other still responds. A missed reply closes the connection at the next check. An empty desktop can stay connected.

Each desktop can send a burst of 16 throws. It regains four throws per second. Its neighbours share a separate allowance of 16 arrivals that refills at eight per second. The relay drops excess throws.

Run `cargo test --locked --release -p sprites-relay` for the [socket tests](relay/src/tests.rs), including secure connections, one-way throws, reconnects and shutdowns. Set `SPRITES_SOAK=1` for that invocation to exercise a ring of 1,024 loopback WebSockets. A separate routing test creates one million in-memory members sharing a single output channel and checks neighbour selection after departures.

### Five-desktop recording

To watch five desktops exchange characters over WebSockets, run these commands from the repository root. Use a new file in an existing output directory.

```console
cargo build --locked --release -p sprites-relay
cargo run --locked --release -p sprites-relay --example connected -- --realtime <output.gif>
```

The [recorder](examples/showcase/connected.rs) starts a relay on an available loopback port and launches five client processes. Each runs its own clock and keeps simulating while a throw is in flight. The recorder collects the panels, checks all eight crossings and stops the processes it started. Only Pip, Glint and Wisp travel. Each desktop uses its own artwork.

In real time the recorder adds 25 ms of delay to each outgoing relay message. **Live relay** shows how long the last handoff took, from departure until the receiving desktop adds the visitor to its scene. Both timestamps come from the recording computer. A coloured segment lights up for each completed crossing. Omit `--realtime` to use a shared clock and reproduce the [five-desktop animation](docs/Connected.gif). Its frames match `Network.gif` from the single-process showcase.

To record against a separate, empty relay, pass its printed loopback address or a secure URL such as `wss://relay.example/v2` after the GIF path. The example expects exactly those five desktops in the ring. A separate relay adds no delay unless you start a local relay with `--delay-ms 25`.

The [client](relay/src/client.rs) queues a flight when a character crosses an edge during `advance`. A separate task handles the socket. The receiving desktop adds visitors during `poll`. No delivery receipt is required.

### Building the installer

Start with the [Windows build tools](#running-from-source), Python 3 and NSIS 3 with `makensis.exe` on your PATH. The [builder](installer/build.py) uses only the Python standard library. From the repository root run

```console
python installer/build.py --test
```

The builder prints the path to the unsigned x64 installer under Cargo's target directory. It builds the three binaries with a static runtime and collects project and dependency notices into `Notices.txt` beside the installed app. With `--test` it runs the desktop and Explorer tests with the same build flags and the [installer tests](tests/installer.rs) using bundled fixtures, a disposable folder and a private registry hive.

To inspect or sign the binaries before packaging, split the build into two steps. Use the folder printed by the first command if you have a custom Cargo target directory.

```console
python installer/build.py --prepare-only --test
python installer/build.py --package target/installer/stage --test
```

The first step puts the binaries, icon and notices in `stage/payload`. With `--test` it also places `installer-tests.exe` beside that folder. The second step runs that test executable to check the installed files byte for byte, then packages the payload without running Cargo. Use a trusted build of the same revision for both steps. Omit `--test` from both commands to skip testing.

For silent installation, pass `/S`. Use `/STARTUP=1` or `/STARTUP=0` to make an explicit choice. Without that option a silent upgrade preserves the sign-in setting. The installed `Uninstall.exe` also accepts `/S`.

Silent setup leaves Sprites closed and never changes the network setting. The next launch reconnects if you previously chose **Online**. With no saved choice, Sprites starts offline.

### Windows thumbnails

On Windows, `cargo build --release -p sprites-thumbnails` builds `sprites_thumbnails.dll` and `sprites-shell.exe`. Run `cargo test --release -p sprites-thumbnails` to exercise the provider and registration in a private registry hive. Neither command registers it with Explorer.

The provider picks a still from a local `.spr` or `.spi` and trims transparent margins. Large and Extra large thumbnails use the largest whole-number zoom that fits the complete pose. A small thumbnail may show a different pose so the whole character fits. Windows can resize cached images when you change views. The desktop and Sprite library keep their usual pixel sizes.

Explorer integration is experimental and opt-in. Run these commands from the folder containing the helper and DLL as the user who will browse the packs.

- `.\sprites-shell.exe install` registers thumbnails for the current user. Use `.\sprites-shell.exe install --icons` to also show per-file icons in Small icons and Details. Both commands refuse to replace a conflicting handler and leave the default application for opening files alone. Check with `.\sprites-shell.exe status`.
- `.\sprites-shell.exe uninstall` removes this copy's thumbnail and icon handlers. [Open With](#open-packs-from-explorer) has its own uninstall command. Uninstall before moving either file.

Explorer supplies the full path to each file. A hidden copy of `sprites-shell.exe` reads that pack and returns its pixels. Sprites never scans the surrounding folder. Windows may continue showing a cached image if you edit only the artwork. Save the `.spr` or `.spi` again so Explorer sees that the file changed.

#### Small icons and Details

While Explorer loads a file, it may show a plain document icon. A per-file icon shows a complete native pose when one fits. In smaller spaces Pip gets a fox portrait, Glint a star, Wisp a little floating face and Wish a heart.

Pack authors can choose one of these badges by setting `"badge"` to `"fox"`, `"star"`, `"wisp"` or `"heart"` in `SPRITE_META_DATA`. Existing packs work unchanged. A character without a badge gets a little pixel creature with an accent from its artwork when available. A spawn-only `.spi` defaults to the heart.

## Licensing

Use the software, documentation and installer source under either the [MIT License](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE), at your option. The original [artwork](LICENSE-ART) is available under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). See [NOTICE](NOTICE) for attribution. Other sprite collections have their own terms.

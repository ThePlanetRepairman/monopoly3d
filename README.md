# MONOPOLY 3D

A 3D Monopoly game in Rust: a software-rendered board, a native SDL2 client,
and an authoritative multiplayer server that also **serves the whole game to
a web browser** - no install needed for your players.

Play solo against the computer, hotseat with friends on one keyboard, or host
a table on your LAN / over the internet and let anyone join from a browser.

The table sits under a night sky - sprinkled stars and slowly drifting
moonlit clouds - with a dark hose rim around the board whose LED segments
glow in the owner's or token's colour as play moves around the board.

## ⬇️ Grab & play — pre-compiled binaries

No Rust toolchain, no build step. Download, `chmod +x <file>`, run:

* **[monopoly3d-x86_64-linux-v0.9.1](https://github.com/ThePlanetRepairman/monopoly3d/releases/download/v0.9.1/monopoly3d-x86_64-linux-v0.9.1)** (~11 MB) —
  the game client for x86-64 Linux (Intel or AMD). Solo vs the computer,
  hotseat, or join any server.
* **[monopoly3d-server-x86_64-linux-v0.9.1](https://github.com/ThePlanetRepairman/monopoly3d/releases/download/v0.9.1/monopoly3d-server-x86_64-linux-v0.9.1)** (~15 MB) —
  the dedicated server for x86-64 Linux. Hosts online games **and serves
  the whole browser client**: players just open
  `http://your-machine:7777/` — zero install for them.
* **[monopoly3d-server-aarch64-linux-v0.8.9](https://github.com/ThePlanetRepairman/monopoly3d/releases/download/v0.8.9/monopoly3d-server-aarch64-linux-v0.8.9)** (~14 MB) —
  the same server for ARM64 Linux (Raspberry Pi 4/5 with 64-bit OS, ARM
  cloud instances, ...). *Still on v0.8.9: the v0.9.x changes are client-side
  + server logic with no ARM-specific breakage, but no v0.9.1 aarch64 binary
  has been built yet — build it on the ARM machine and attach it to the
  v0.9.1 release.*

Self-contained by design: the client embeds all four language board prints
(zlib-compressed at compile time, ~1.2 MB each) plus the title-deed card art
for all four languages, and the server embeds the entire browser client.
Both are stripped — no libraries to install.

Older binaries are periodically cleaned up to keep the repo lean; the
[releases page](https://github.com/ThePlanetRepairman/monopoly3d/releases)
top entry is always the newest build.

## How the browser client works

The dedicated server speaks two protocols on **one port**:

* a WebSocket upgrade gets the authoritative game server,
* a plain HTTP GET gets the embedded browser client (a WebAssembly build of
  the same game code, served straight out of the server binary).

So the whole "install" a remote player needs is:

```
http://your-server:7777/
```

The page pre-fills the server address, so **CONNECT** works with one click.
The browser client is the full game: menus, lobby, rules, trades, auctions,
shoutbox - it shares every line of game code with the native client, board
prints (US, NL, UK, DE) included.

## Playing while you wait

* **Solo against the computer**: the native client starts a local game in
  two clicks. Need to go online? Open OPTIONS > NETWORK from inside the game
  - your local game is *parked* into the save slot and offered back to you
  from the main menu, so nothing is lost when you come back from a network
  session.
* **Host and start without strangers**: in the lobby, **START WITH AI** fills
  every empty seat with the computer immediately; or wait - seats fill up as
  friends click your game in the server's list.
* **See the rules before joining**: every hosted game shows its house rules
  right under its name in the server's game list, and again in the lobby.

## House rules (local AND networked)

The RULES button (start menu, network settings, and lobby) edits the same
rules in both modes. In a network game the host's choices travel with the
room, every client sees them, and the server enforces them once play
starts. The defaults follow official Monopoly; each toggle is a classic
house rule a table can agree on:

* **Auctions** *(on — official rule)* — a property the landing player
  declines to buy goes to auction. Everyone at the table may bid, including
  the player who declined.
* **Extra $200 on GO** *(off)* — passing GO pays $200 as usual; with this
  house rule, landing **exactly** on GO pays an extra $200 on top.
* **Unlimited housing** *(off)* — officially the bank runs out of buildings
  (32 houses, 12 hotels). This removes the shortage: you can build as long
  as you have the cash.
* **Uneven building** *(off)* — officially, buildings in a colour group
  must stay even (no lot may differ by more than one house/hotel from its
  neighbours). This switch lifts that restriction.
* **Free parking landing** *(default: tax pot)* — what landing on FREE
  PARKING actually means. Three flavours, cycled with one click:
  * **Tax pot** *(default)* — every tax, jail fine and card fee is not paid
    to the bank but drops into a pot in the middle of the board; the first
    player to land on FREE PARKING collects the whole pot.
  * **Official** — nothing happens; FREE PARKING is just a safe corner.
  * **Bank $200** — the bank pays the landing player a flat $200.

## Public server directory

Every server can browse a **shared list of Monopoly servers on the
internet** and hop straight into one: in the NETWORK menu, click **PUBLIC**.
The list is ping-verified - an entry only survives if its server actually
answers - so dead or moved servers drop out on their own within a cycle.

* **Browsing is always on and harmless.** Your server fetches the shared
  list and shows it; nothing about your machine is published.
* **Advertising is opt-in, per host.** Only a server whose owner ran the
  setup wizard (or passed `--advertise` *and* set a public IP) writes
  itself into the shared list. The default is OFF - your IP never leaves
  your machine without an explicit yes.
* **Self-cleaning list.** Every advertising server re-checks all other
  entries each cycle and removes dead ones from the shared file, so the
  list repairs itself even if it is ever vandalised. Before anything is
  treated as "deleted", the directory *site* itself is probed - a down
  website or your own offline network never triggers a wipe.

### Host setup: `--setup`

```sh
./target/release/monopoly3d-server --setup
```

A guided wizard walks through the two things that actually stop a home
server from being reachable: **router port forwarding** (step-by-step,
including the DHCP reservation tip) and **consent to publish your public
IP** (looked up for you, or typed by hand). It explains CGNAT honestly -
most home lines, in the Netherlands included, have no public IP to forward
to - and ends with a mobile-data reachability test so you *know* it works.
The wizard also stores an optional **edit key** (handed out by the project
maintainer); without one a server can browse the list but cannot add
itself to it.

In-game (loopback connections only): the NETWORK menu grows a **SERVER**
button opening a host-settings overlay with:

* a condensed **port-forwarding explainer** - which router port to map to
  this machine's LAN IP and port (the LAN address is detected for you);
* editable **external IP + port fields** with a SAVE button (the server
  validates and persists them, and an empty IP clears the address) and a
  **DETECT** button that looks the external IP up for you via public echo
  services (ipify / icanhazip / ifconfig.me, tried in order) and prefills
  the field - SAVE still has to be pressed to keep it;
* **LAN-aware self entry**: peers on the host machine itself or on the
  server's own subnet are shown the server's directly reachable address
  (127.0.0.1 / the LAN IP) instead of the public one, so they never depend
  on the router hairpinning the public IP back; internet players keep the
  public address and every other listed server is shown unchanged;
* the advertising toggle, with an unavoidable
  **"ARE YOU SURE? CLICK OK TO ADVERTISE YOUR SERVER TO THE WORLD"**
  confirmation before anything is published; switching off needs no
  confirmation;
* directory status and edit-key presence.

The server refuses these settings from anywhere but localhost - including
IPv4 localhost connections to the dual-stack listener - so strangers
cannot flip your host config.

Other switches: `--config <file>` (default `monopoly3d-server.conf`),
`--advertise` / `--no-advertise` to override the stored choice.

Trust model: directory entries are untrusted input. They are displayed
and pinged - never auto-connected to - and a browser client cannot reach
the directory API itself (the game server relays for it, CORS and all).

## Quick start

```sh
cargo build --release

# local game (vs AI or hotseat)
./target/release/monopoly3d

# server for online play - also serves the browser client
./target/release/monopoly3d-server              # dual-stack, port 7777
./target/release/monopoly3d-server --bind 127.0.0.1:7777
./target/release/monopoly3d-server --setup      # guided public-directory setup
```

Then open `http://localhost:7777/` in a browser, or run the native client and
type the server address in the NETWORK menu.

Firewall: open ONLY the server port, e.g. `ufw allow 7777/tcp`.

### Building from source

`cargo build --release` works straight from a fresh clone - the generated
browser client (`src/www/gen/monopoly3d_web.js` and `..._bg.wasm`) is
committed, so the server embeds a fully working browser client with no
extra tools. The desktop client and the server need nothing but a Rust
toolchain (rustup).

To rebuild the browser client yourself after changing `webclient/`:

1. `rustup target add wasm32-unknown-unknown`
2. `cargo install wasm-bindgen-cli@0.2.100` - the CLI version must match
   the `wasm-bindgen` crate pinned in `webclient/Cargo.toml`, otherwise
   wasm-bindgen refuses to run ("bindgen format" schema error).
3. `./build_web.sh` - builds, stages and (if `wasm-opt` from binaryen is
   installed) shrinks the client. Then rebuild the server to embed it:
   `cargo build --release`.

## Security model (why players cannot cheat)

* ALL game state lives on the server. Clients receive read-only snapshots.
* Clients only send intentions ("I want to roll"); every intention is
  validated against the rules (turn order, phase, ownership, cash, jail...).
  A hacked client can at best propose an illegal move, which is rejected.
* Dice are rolled by the server's RNG; the client never sees the future.
* Seats are protected by a random 128-bit token issued at join time.
* Room rules are host-only: a joiner cannot rewrite them (the server says no),
  and they lock in when the game starts.
* Chat is allow-list sanitized (printable ASCII), capped at 120 characters,
  cooldown-limited to one message per 400 ms per connection, and seated
  players chat under their server-side seat name - no spoofing.
* Resource limits: 16 KiB per message, 30 msg/s per connection (spam =
  disconnect), 8 connections per IP, 120 s idle timeout, at most 256 rooms
  with a 300 s TTL for abandoned lobbies.
* The HTTP side serves exactly three embedded files and nothing else: no
  filesystem access, no shell, no saved data, no path traversal.

### Exposing it to the internet

The server has **no TLS and no logins** - by design, seats are token-protected
but identities are not. Anyone who reaches the port can browse the game list,
use the shoutbox and join a game as a player. That is fine among friends; for
anything wider, put it behind a TLS reverse proxy or a VPN/tunnel (Tailscale,
WireGuard, ngrok, ...) and expose only that.

## Game rule notes

* Standard Monopoly: buy properties, pay rent, jail, Community Chest /
  Chance cards, up to **four houses** per property (the fifth build turns
  them into a hotel) with the official even-build rule.
* **Debts give you a fighting chance**: when a bill (rent, a card, a tax)
  exceeds your cash you are not eliminated on the spot. Buildings sell to
  the bank first, then you may mortgage or trade to raise the money - even
  mid-turn. Only when the debt outruns *everything* you own (cash,
  mortgage value, buildings, trade partners) do you go bankrupt, and that
  is always your own declaration. Landing on an unowned lot you cannot yet
  afford keeps the buy popup open: mortgage or trade, and BUY lights up the
  moment the cash is there.
* **Sudden death**: in a 2-player game without trading, a board where all
  property is split between the two sides can circulate rent forever. To
  keep games finite, after 500 turns the wealthiest player at the table
  (cash + property value) wins.
* **The computer players**: the AI buys properties it can afford while
  keeping a cash reserve, values completing a colour group, and bids in
  auctions up to roughly one and a half times a property's price. As soon
  as it owns a full colour group it starts building houses. In jail it
  rolls for doubles first; once it is flush (over $300) or the game has
  passed turn 60, it pays the $50 fine (or plays a Get Out of Jail Free
  card) instead of waiting.

## Deterministic games (for testing)

Set `MONOPOLY_SEED=<u64>` in the server's environment to get reproducible
dice. The e2e test uses this.

## Tests

```sh
cargo test                     # unit + engine sim
cargo test --test e2e          # full WebSocket game end-to-end
MONOPOLY_SEED=7 cargo test --test e2e
```

The e2e test starts the real server binary, hosts a room, joins a second
player, verifies that a cheating client is rejected, plays a full game to
game-over, and shuts everything down.

## Architecture

* `src/game.rs` - pure rules engine, no I/O (also used headless in tests)
* `src/bin/server.rs` - tokio + tungstenite authoritative server, rooms,
  lobby codes, AI driver, rate limiting, embedded browser-client hosting
* `src/main.rs` + `src/render.rs` - software 3D renderer and SDL2 client
* `webclient/` - the WASM browser client: same game code, DOM input shell,
  WebSocket backend; `./build_web.sh` stages it into `src/www/gen` so the
  server binary carries it


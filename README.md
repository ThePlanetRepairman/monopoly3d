# MONOPOLY 3D

A 3D Monopoly game in Rust: a software-rendered board, a native SDL2 client,
and an authoritative multiplayer server that also **serves the whole game to
a web browser** - no install needed for your players.

Play solo against the computer, hotseat with friends on one keyboard, or host
a table on your LAN / over the internet and let anyone join from a browser.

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
shoutbox - it shares every line of game code with the native client.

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
struct in both modes. In a network game the host's choices travel with the
room, every client sees them, and the server enforces them once play starts:

* **Auctions** - officially declined lots go to auction (official rule)
* **Extra $200 on GO** - landing exactly on GO pays twice
* **Unlimited housing** - ignore the bank's 32 houses / 12 hotels
* **Uneven building** - skip the official even-build rule
* **Free parking landing** - three house-rule flavours, cycled with one
  click: *tax pot* (default: fines and fees collect in the middle of the
  board and FREE PARKING pays out the pot), *official* (nothing happens),
  or *bank $200* (a fixed payout from the bank)

## Quick start

```sh
cargo build --release

# local game (vs AI or hotseat)
./target/release/monopoly3d

# server for online play - also serves the browser client
./target/release/monopoly3d-server              # dual-stack, port 7777
./target/release/monopoly3d-server --bind 127.0.0.1:7777
```

Then open `http://localhost:7777/` in a browser, or run the native client and
type the server address in the NETWORK menu.

Firewall: open ONLY the server port, e.g. `ufw allow 7777/tcp`.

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

## Game rules notes

* Standard Monopoly: buy, pay rent, jail, Community Chest / Chance cards,
  houses & hotels with the even-build rule.
* **Sudden death**: without trading, a 2-player game where all property is
  split can circulate rent forever. Classic house rule keeps it finite:
  after 500 turns the wealthiest player (cash + property value) wins.
* The AI builds houses when it holds a monopoly, and pays the $50 jail
  fee when rich or in the late game.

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

## Pre-compiled binaries (x86-64 Linux)

Ready-made client and server for v0.7.2 are attached to the
[v0.7.2 release](../../releases/tag/v0.7.2):

- `monopoly3d-x86_64-linux-v0.7.2` - the game/client (~54 MB)
- `monopoly3d-server-x86_64-linux-v0.7.2` - dedicated server + browser
  client (~15 MB; listens on port 7777, serves http://host:7777/)

After downloading, make them executable with `chmod +x <file>` and run. They
work on any modern x86-64 CPU (Intel or AMD, including Ryzen). The client is
large because the four language board textures are embedded in the binary at
compile time; the server is large because the whole browser client is
embedded in it.

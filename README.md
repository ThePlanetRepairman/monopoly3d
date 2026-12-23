# MONOPOLY 3D

A 3D Monopoly game in Rust with an authoritative multiplayer server.
Play locally against the AI, or host a game for friends over the internet.

## Quick start

```sh
cargo build --release

# local game (vs AI or hotseat)
./target/release/monopoly3d

# server for online play
./target/release/monopoly3d-server            # listens on 0.0.0.0:7777
./target/release/monopoly3d-server --bind 127.0.0.1:7777
```

Firewall: open ONLY the server port, e.g. `ufw allow 7777/tcp`.

## Security model (why players cannot cheat)

* ALL game state lives on the server. Clients receive read-only snapshots.
* Clients only send intentions ("I want to roll"); every intention is
  validated against the rules (turn order, phase, ownership, cash, jail...).
  A hacked client can at best propose an illegal move, which is rejected.
* Dice are rolled by the server's RNG; the client never sees the future.
* Seats are protected by a random 128-bit token issued at join time.
* Messages are capped at 16 KiB and 30 msg/s per connection (spam = disconnect).
* No filesystem access, no shell, no saved data on the server.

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
  lobby codes, AI driver, rate limiting
* `src/main.rs` + `src/render.rs` - software 3D renderer and SDL2 client

## Pre-compiled binaries (x86-64 Linux)

Ready-made client and server for v0.6.3 are attached to the [v0.6.3 release](../../releases/tag/v0.6.3):

- `monopoly3d-x86_64-linux-v0.6.3` — the game/client
- `monopoly3d-server-x86_64-linux-v0.6.3` — dedicated server (listens on port 7777)

After downloading, make them executable with `chmod +x <file>` and run. They work on any
modern x86-64 CPU (Intel or AMD, including Ryzen). The client is ~53 MB because the four
language board textures are embedded in the binary at compile time.

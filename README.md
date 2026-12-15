# NetStorm Reimplemented

A new engine for **NetStorm: Islands at War** (Titanic Entertainment /
Activision, 1997), written from scratch in Rust with [Bevy](https://bevyengine.org).

NetStorm was a real-time strategy game played on floating islands in the
sky. High priests command their followers and bridge the gaps between
islands with Tetris-like pieces. Each side builds cannons and harnesses
storm energy to cut the enemy's bridges and sacrifice their priest. The
official servers closed in 2002. This project brings the game back on
modern systems, with peer-to-peer multiplayer that works across the
internet.

> **You need the original game.** This repository contains no game data,
> artwork, sound or music. The engine reads the files from your own
> NetStorm CD or install directly, with no conversion step.

## Features

- **Faithful rules.** Units, weapons, energy, bridges, territory,
  construction and victory all follow the original. Unit stats come
  straight from the game's own `.type` files.
- **The original look and sound.** The start screen, dialogs, in-battle
  panels, sprites, island tiles, music, sounds and movies come from your
  data files.
- **Single player.** All 17 campaign missions, the tutorials, and
  skirmishes against computer opponents. The computer opponents follow
  the original game's AI.
- **Multiplayer.** The Serenisphere lobby with zones, rings and islands.
  Battles run peer to peer in deterministic lockstep, and desyncs are
  detected by checksum.
- **Browser-ready networking.** Battles travel over WebRTC data channels,
  so the protocol is the same one a future WebAssembly build will use.
- **Modding.** A mod is a folder that overlays the game's data. Unit
  balance is a text edit.
- **A data inspection tool.** `nstool` lists, extracts and exports
  archives, sprites, unit definitions, missions and movies.

## Getting started

### 1. Get the original data

You need a NetStorm CD or install directory. It must contain
`netstorm.tarc` or the `d/` folder. The engine looks for it in this order:

1. The `NETSTORM_DIR` environment variable.
2. A `game/` folder in the current directory or any of its parents.
3. The current directory itself.
4. `--game DIR` on the command line.

### 2. Build

You need Rust 1.85 or newer.

```sh
cargo build --release -p ns_game
```

On Windows the project builds with either the MSVC toolchain or the GNU
toolchain (`x86_64-pc-windows-gnu`) with MinGW-w64. For the GNU toolchain
in Git Bash, run `. ./env.sh` first to put MinGW on the `PATH`.

The game is `target/release/netstorm.exe`. It needs no extra DLLs, so you
can copy it anywhere. Put it next to a `game/` folder holding your NetStorm
data, or point it there with `NETSTORM_DIR` or `--game`.

### 3. Play

```sh
netstorm                          # the original start screen
netstorm --skirmish --ai 3        # you against three computer lords
netstorm --mission surrounded     # jump straight into a campaign mission
netstorm --help                   # every option
```

Your settings and campaign progress are saved in `options.ini`, and the
multiplayer record in `profile.ini`, both in the game's folder beside
`netstorm.exe`.

## Multiplayer

The **Multiplayer** button goes to the Serenisphere. The public server at
`wss://netstorm.crowdpc.net` is tried first, then your local network, and
failing both, your own game offers to become a server.

The server only does matchmaking: it runs the lobby and introduces the
players. Battles never pass through it. One player's game hosts the battle
and the others connect to it directly over WebRTC. When two players can't
reach each other directly, for example behind strict routers, a TURN
relay carries the battle instead. The public server provides one.

To run your own server:

```sh
cargo build --release -p ns_net --bin netstorm-server
netstorm-server --port 6800 --name "My Serenisphere"
netstorm --server my.host.name    # players point their game at it
```

There are also quick direct games without the lobby: `--host` on one
machine and `--join HOST` on the other. See
[docs/ENGINE.md](docs/ENGINE.md#network) for TLS, STUN/TURN and
deployment.

## Modding

A mod is a folder laid out like the game's data (`d/…`, `sound/…`). Its
files replace or add to the original files with the same path:

```sh
mkdir -p mods/cheap/d
nstool cat d/raincannon.type > mods/cheap/d/raincannon.type   # edit "cost = 600;"
netstorm --mod mods/cheap --skirmish
```

Every player in a network game must load the same mods.

## Project layout

| Crate | Role |
|-------|------|
| `ns_formats` | Readers for the original file formats: archives, the `.type` language, sprite banks, palettes, GIFs, missions, fort maps, Smacker movies and WinHelp files. |
| `ns_sim` | The deterministic simulation: rules, islands, bridges, construction, energy, weapons, the computer opponents. Headless, with no rendering dependencies. |
| `ns_net` | Lockstep peer-to-peer multiplayer over WebRTC or TCP, the Serenisphere protocol, and `netstorm-server`. |
| `ns_game` | The Bevy client: screens, rendering, sound, input. |
| `ns_tools` | `nstool`, the data inspection CLI. |

The crates depend in one direction only:
`ns_game → ns_net → ns_sim → ns_formats`. Everything except `ns_game`
builds and tests without a GPU.

## Testing

```sh
cargo test --workspace     # formats, rules, determinism, networking
scripts/smoke.sh           # end to end: skirmish, mission and a network game
```

The data-driven tests run against the real game files and skip themselves
when the data isn't present. They decode every archive entry, sprite bank
and mission. They also replay every mission twice with the computer in
every seat and require identical results.

## Documentation

[docs/ENGINE.md](docs/ENGINE.md) is the full technical reference. It covers
the interface screen by screen, how each rule was matched to the original,
the network design, modding, and the current status and known gaps.

## How this was made

This reimplementation was created by **Claude Opus 5.5**, Anthropic's AI
model, working in Claude Code under the supervision of
[@paintenzero](https://github.com/paintenzero).

Claude wrote the code, the tests and the documentation. The supervisor set
the direction and the constraints, made the design decisions, and reviewed
and tested the work. Each format and
mechanic was reimplemented from a study of how the original game behaves.
The code cites the original function each one corresponds to.

## License

The code is released under the [MIT License](LICENSE). The license covers
this repository's code only, not NetStorm or its data.

## Legal

This is an unofficial fan project. It is not affiliated with or endorsed by
Activision or Titanic Entertainment. *NetStorm: Islands at War* and its
assets belong to their respective owners. This repository contains only
original code. To play, you need your own copy of the game.

# Bounce House

A multitrack recorder for band practice. It records every input of your audio
interface to its own WAV, lets you mark and name takes while you play, and
bounces each named take to an MP3 in the background. Afterward you can play
the session back and clean up the takes.

There's a Mac app and a terminal app. They share the same engine and the same
sessions.

I built it for my own band and only use it on macOS.

## Download

Get the DMG from the [latest release](https://github.com/dpbus/bounce-house/releases/latest)
and drag Bounce House to Applications. It needs macOS 26 on Apple Silicon.

The terminal app isn't packaged yet, so build it from source.

## Building

You'll need Rust and a C compiler (LAME gets built from source).

```sh
cargo run --release -p bounce-house
```

For the Mac app, open `macos/BounceHouse.xcodeproj` in Xcode 26 and run it.
The Rust engine builds as part of the Xcode build.

Use release builds for real sessions. Bouncing is a lot slower in debug.
Debug builds do list a few fake input devices, which is handy when no
interface is plugged in.

To make a Mac release, run `scripts/release-mac.sh`. It expects a Developer ID
certificate in your keychain and notary credentials saved with
`xcrun notarytool store-credentials bounce-house-notary`.

## Using it

A session records once. When you stop, you can review it but not add to it.
Start a new session to record again.

While recording, `Space` drops a marker and `T` ends a take and asks for its
name. Named takes start bouncing right away. In review you can play it back,
add markers, and name, rename, merge or delete takes.

In the Mac app it's all in the menus. In the terminal app, `?` lists every
key. The main ones:

| Key | |
|---|---|
| `R` | Record |
| `Space` | Marker while recording, play/pause in review |
| `T` | End a take and name it |
| `N` | Name the take you're on |
| `P` | Pause |
| `Esc` | Stop |
| `L` | Takes list |
| `C` | Channels |
| `Ctrl+N` | New session |

Templates save which channels are armed and what they're called. Pick one
when you start a session, or pass `-t <name>` to the terminal app.

## Bouncing

Each MP3 is 192 kbps stereo, summed from every track with `1/√N` scaling and
normalized to -14 LUFS with a -1 dBTP ceiling. Those settings are hardcoded
for now.

Renaming a take renames its MP3. Merging or deleting a take deletes the MP3 it
replaces.

## Files

```
~/Music/Bounce House/
├── Sessions/<name>/
│   ├── <name>.bhsession      markers, takes, bounce status
│   ├── tracks/
│   │   └── ch07-Kick.wav     one mono WAV per channel
│   └── cache/
│       └── waveform.peaks    rebuilt from the tracks if deleted
├── Bounces/<name>/
│   └── <take>.mp3
└── Templates/
    └── <name>.toml

~/.config/bounce-house/
├── config.toml               where the folders above live
└── state.toml                the last input and template you used
```

Sessions are named after the time they started until you rename them. The
`.bhsession` file is plain TOML and is saved on every change, so a crash loses
at most the last second of audio. Double-click it to open the session in the
Mac app. Older sessions have a `session.toml` instead, which still works.

## How it works

The workspace has three crates: `core` is the engine, `tui` is the terminal
app, and `ffi` exposes the engine to the Mac app in `macos/` through UniFFI.
The engine runs the app on its own thread at 60 Hz. The apps send it actions
and draw from snapshots of its state.

Audio never waits on a lock. The input callback pushes samples into a
10-second ring buffer, and a disk writer drains it into the WAVs, flushing
every second. Bounces run one at a time on a worker that waits for the take
to be on disk, then sums it, measures loudness with `ebur128` and encodes it
with LAME. Playback has its own reader thread that keeps a quarter second of
audio queued for the output.

## Roadmap

- Split a take without deleting it first
- Show bounce progress
- Choose the output device (it uses the system default)
- Per-channel gain and pan in the bounce
- Configurable bounce settings
- Click to seek in the terminal app
- A packaged terminal app

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).

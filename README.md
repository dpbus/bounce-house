# bounce-house

Terminal multitrack recorder for band practice. Records every channel of a
multi-channel audio interface to its own track, lets you mark and name takes
while you play, and bounces each named take to a stereo MP3 in the background.
When you stop, you can play the session back, skip around it, and fix up the
takes.

## Goals

- Record a full band session with each channel on its own lossless track
- Mark and name takes by hand during play, without breaking flow
- Bounce each take to a shareable MP3 automatically, loudness-normalized
- Never drop a sample. The audio callback never blocks, the recording buffer
  has 10 seconds of headroom, and the WAVs are flushed to disk every second
- Make it easy to go back through a long practice afterward and pull out
  the takes worth keeping

Built for my own band. Tested on macOS with CoreAudio; the rest of the
stack is portable but untested elsewhere.

## Build

Needs Rust (edition 2024) and a C compiler (LAME is built from source).

```sh
cargo run --release
```

Use the release build for real sessions. Bouncing and building the waveform
for a long session are a lot slower in a debug build.

Debug builds also list a few fake input devices, so you can try the UI
without an interface plugged in.

## How a session goes

1. **Home screen.** Every launch starts here. The left panel sets up a new
   session: pick the input device and a template, check which channels are
   armed and how much recording time the disk has left, then hit Start. The
   right panel lists past sessions grouped by date, with a preview of each
   one's takes. `←`/`→` switches panels and `B` opens a session's bounces in
   Finder.
2. **Record.** `R` starts recording. `Space` drops a marker, `T` drops one and
   names the take you just played, and `P` pauses. Every take you name starts
   bouncing right away.
3. **Stop.** `Esc` stops, and stopping is final: one recording per session.
   To record again, `Ctrl+N` takes you back home to start a new one.
4. **Review.** After you stop, or when you open a past session, you can play
   it back, skip around, drop new markers, and name, rename, merge or delete
   takes.

## Keys

`?` shows every key in the app. The main ones:

**Recording**

| Key | Action |
|---|---|
| `R` | Start recording (once per session) |
| `Space` | Drop a marker |
| `T` | Drop a marker and name the take you just played (`Esc` skips, keeping the marker) |
| `N` | Name or rename the last take |
| `Backspace` | Remove the last marker, if no take uses it |
| `P` | Pause / resume |
| `Esc` | Stop (`y` to confirm) |

**Review**

| Key | Action |
|---|---|
| `Space` | Play / pause from the playhead |
| `←` / `→` | Back / forward 5 seconds |
| `Shift+←` / `Shift+→` | Back / forward 30 seconds |
| `↑` / `↓` | Skip to the previous / next marker |
| `Home` / `End` | Go to the start / end |
| `M` | Drop a marker at the playhead |
| `T` | Drop a marker and name the take before it |
| `N` | Name or rename the take under the playhead |
| `Backspace` | Remove the marker the playhead is on |

New markers can't go inside a named take. Delete the take first, or merge it.

**Anywhere**

| Key | Action |
|---|---|
| `L` | Takes list |
| `Ctrl+N` | Home: start a new session or open another |
| `Ctrl+O` | Open a past session |
| `C` | Channel picker (before recording) |
| `Ctrl+S` / `Ctrl+L` | Save / load a template (before recording) |
| `W` | Cycle the waveform window (live) |
| `[` / `]` | Scroll the channel strips |
| `,` | Settings |
| `Q` / `Esc` | Quit |

**Takes list**

Lists every part of the recording between two markers, named or not.

| Key | Action |
|---|---|
| `↑` / `↓` or `j` / `k` | Move |
| `Enter` | Name or rename |
| `Space` | Play / stop the selected part (after recording) |
| `M`, then `↑` / `↓`, `Enter` | Merge into the part above or below |
| `Backspace`, then `Enter` | Delete the take and its MP3. The part stays, unnamed |
| `Esc` / `L` | Close |

**Channel picker**

| Key | Action |
|---|---|
| `↑` / `↓` or `j` / `k` | Move |
| `Space` | Arm / disarm |
| `Tab` | Rename the channel |
| `Esc` | Close |

The channel picker shows live meters for every input on the device, armed or
not, which helps figure out which physical input is carrying which signal.

## Review

The waveform shows the whole recording with the playhead on it, and the
channel strips meter each track as it plays. The timeline panel on the right
shows the takes in order, with the playhead in its left margin and the take
you're in highlighted. Its bottom line shows where the playhead is and how
far into the current part you are.

The waveform is built while you record and saved next to the session, so
reopening a session is instant. Sessions recorded before that was saved get
their waveform built in the background the first time they're opened.

Playback goes to the default output device.

## Templates

A template is a saved set of channel labels and arm states. Save one with
`Ctrl+S` and load it with `Ctrl+L`, or pick it on the home screen. Templates
live in `Templates/` and can be organized into folders. A session remembers
which template it came from. If you change the channels during a session,
quitting offers to update that template.

You can also start with a template already picked: `-t <name>` or
`-t <path>`.

## Bouncing

Naming a take bounces it automatically, during recording or in review. The
timeline panel and takes list show each take's bounce status. Renaming a take
renames its MP3, and merging or deleting a take deletes the MP3 it replaces.

Each MP3 is 192 kbps stereo, summed from all recorded tracks with `1/√N`
scaling and **loudness-normalized to -14 LUFS** (the Spotify/YouTube target),
with a `-1 dBTP` true-peak ceiling so the gain stage never clips. Silent takes
(below -70 LUFS) skip normalization.

Bitrate, LUFS target, and channel weighting are hardcoded for now. They're on
the roadmap.

## Files

```
~/Music/Bounce House/
├── Sessions/<timestamp>/
│   ├── <timestamp>.bhsession tracks, markers, takes, bounce status; opens the session
│   ├── tracks/
│   │   └── ch07-Kick.wav     one mono WAV per armed channel, ready to drag into a DAW
│   └── cache/
│       └── waveform.peaks    the review waveform, rebuilt from the tracks if deleted
├── Bounces/<timestamp>/
│   └── <take>.mp3            one stereo MP3 per named take
└── Templates/
    └── <name>.toml           saved channel layouts (folders are fine)

~/.config/bounce-house/
├── config.toml               where the three folders above live (also set with ,)
└── state.toml                the last input and template you used
```

The `.bhsession` file is plain TOML, saved every time something changes, so
a crash loses at most the last second of audio and nothing you've marked or
named. Older sessions kept it as `session.toml`, which still opens.

## How it works

A Cargo workspace: the core is a library, and the TUI is one client of it.

```
crates/tui/src/
├── main.rs             entry, CLI parsing
└── ui/                 ratatui: home screen, panels, modals, keymap

crates/ffi/src/
└── lib.rs              the engine for the Mac app, via UniFFI (scripts/build-engine.sh)

crates/core/src/
├── app.rs              App: settings, the bouncer, and the home screen or open session
├── mode.rs             live (Recorder) vs review (Player), and the transport state
├── dispatch.rs         actions the UI sends to the app
├── availability.rs     what can happen when, and why not
├── recorder.rs         the input device, live channels, meters, and the active capture
├── capture.rs          one recording in progress (spawns and joins the disk writer)
├── player.rs           review: the playhead, playback, waveform, and track meters
├── playback.rs         one run of playback over a range of the recording
├── session.rs          Session: tracks + timeline; saves to its .bhsession on every change
├── session_files.rs    where a session's files go
├── timeline.rs         markers, takes, and bounce status
├── scene.rs            the channel layout: labels and arm states
├── template.rs         saved scenes
├── bouncer.rs          runs bounces and gets each result back to its session
├── bounce.rs           one bounce: hound → sum → LUFS-normalize → LAME → MP3
├── peak_map.rs         the whole-recording waveform, and building it from the tracks
├── level_history.rs    the scrolling live waveform
├── meters.rs           channel meters with peak hold
├── disk_space.rs       free space and recording time left
├── audio/              cpal input and output, disk writer, track reader, fake devices
└── ...                 small helpers (paths, settings, units, last_used)
```

Threads:

- **UI**: event loop, draws frames, mutates state
- **Input callback**: cpal-managed; pushes raw frames into a 10-second ring
  buffer
- **Disk writer**: drains that buffer into one WAV per track, flushes every
  second to keep the headers current, and builds the waveform as it goes
- **Bounce worker**: takes jobs one at a time, waits for the take's end to be
  safely on disk, then streams it through hound → sum → ebur128 (loudness)
  → LAME
- **Track reader**: during playback, mixes the tracks and keeps a quarter
  second of audio queued for the output
- **Output callback**: cpal-managed; plays what the track reader queued
- **Waveform scan**: only for sessions opened without a saved waveform

No locks on the audio threads. Cross-thread state is atomics (sample
position, frames flushed and played), ring buffers for audio and level
readings, and channels for control and bounce jobs.

## Roadmap

- Click the waveform to seek
- Split a take in two without deleting it first
- Show bounce progress, not just "bouncing"
- Pick up an interrupted waveform scan where it left off
- Choose the output device for playback
- Per-channel gain/pan applied during the bounce (currently a flat sum)
- Configurable bounce settings (bitrate, LUFS target)

## Dependencies

[`cpal`](https://crates.io/crates/cpal),
[`ratatui`](https://crates.io/crates/ratatui),
[`crossterm`](https://crates.io/crates/crossterm),
[`rtrb`](https://crates.io/crates/rtrb),
[`hound`](https://crates.io/crates/hound),
[`mp3lame-encoder`](https://crates.io/crates/mp3lame-encoder) (vendors
LAME, statically linked, no system `libmp3lame` needed),
[`ebur128`](https://crates.io/crates/ebur128) (LUFS / true-peak),
[`clap`](https://crates.io/crates/clap),
[`serde`](https://crates.io/crates/serde) +
[`toml`](https://crates.io/crates/toml) (settings and session files),
[`uuid`](https://crates.io/crates/uuid),
[`palette`](https://crates.io/crates/palette),
[`chrono`](https://crates.io/crates/chrono),
[`rand`](https://crates.io/crates/rand),
[`libc`](https://crates.io/crates/libc) (free disk space).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).

# Architecture

One program, `geeknet-recording`, written in Rust. It runs as two processes on the studio's computer, and a browser on the same computer or in the same network controls it.

```mermaid
flowchart LR
  subgraph browser [Browsers: computer, second screen, tablet]
    pages[Pages in Hebrew, Arabic, English]
  end
  subgraph computer [The studio's computer]
    studio["Studio process<br/>pages, sign-in, projects, undo, library, KORG sets"]
    engine["Engine process<br/>record, play, mix, keys, rhythms, MIDI"]
    disk[("A folder for each song<br/>project.json, takes as WAV")]
  end
  card[Sound card]
  korg[KORG or a MIDI keyboard]
  pages -- "HTTPS and a WebSocket: commands, meters" --> studio
  studio -- "JSON lines" --> engine
  engine -- "24-bit WAV" --> disk
  studio --> disk
  engine <-- "Core Audio, ALSA, WASAPI" --> card
  engine <-- "Core MIDI, ALSA, WinMM" --> korg
```

**No recorded sound passes through the browser.** It sends commands and receives numbers for the meters. Closing it changes nothing in the studio.

## Two processes

The studio process keeps the projects and answers the browser. The engine process does nothing but sound. If the engine falls, the studio starts it again, and what was recorded until then is found through a journal, `recording.json`, that is written before every recording. If the studio process ends, the engine sees that its input has closed, finishes the recording and ends too.

## Inside the engine

The sound card calls two functions in threads of its own: one brings what the microphones heard, one asks for what the headphones play. They never wait, allocate memory or touch a disk. Rings without locks connect them with the rest:

```mermaid
flowchart LR
  tape[Reads the disk ahead] -- 2 seconds --> out[Output call: tracks, keys, band, mixer]
  out --> phones[Headphones]
  mic[Microphones] --> in[Input call]
  in -- 10 seconds --> writer[Writes 24-bit WAV]
  in -- monitoring --> out
```

When the singer's headphones have outputs of their own, every track goes through the mixer once and is then added to two mixes, so that the second one costs little. Both come out equally late, and a singer who hears either is recorded in the right place. The microphone at the desk is added at the very end, after everything that a recording or an export takes.

A disk that stops for up to ten seconds costs nothing. After that the missing part becomes silence of the same length, so that everything that follows stays in place, and the studio says so.

**Placement.** Every call carries the time at which its first frame was at the microphone, or will be at the headphones. A recording is placed by these times, not by the moment at which the computer got the sound. A cable from output 1 to input 1 measures what a card does not tell, once for each card, rate and buffer.

**When a card loses frames**, its own clock tells how many. They become silence in the recording, and the song skips the same time, because the singer did not stand still.

**On Linux** the program asks ALSA what each card can really do, puts both directions on one clock (cpal counts each from its own start), runs the two threads with real-time priority and keeps the engine's memory from being swapped out. When no one has chosen a card, a card that was plugged in and has both inputs and outputs comes first, and the loudspeakers of a screen last.

## The mixer

The same code runs while playing and while exporting, so the exported file is what was heard. Each track: low cut, five-band equalizer, gate, compressor, de-esser, pan, volume, and how much of it goes to the shared reverb and delay. The mix: equalizer, compressor and a limiter that looks ahead. The delay of the limiter is taken into account when a recording is placed.

## Keys and rhythms

Fourteen instruments and the drums are computed while they play. Nothing is a recording of an instrument, and nothing comes from KORG. Each of the twelve notes can be lowered by a quarter tone; thirteen maqams do it by themselves. The keys and the band can be recorded as tracks and need no correction for latency.

## Projects

A folder for each song holds `project.json`, the takes (`T<track>-<number>.wav`, never changed after they were recorded), kept versions, and exports. Editing changes only the description: which part of which take is heard, where, and with which fades. 200 steps can be undone. Every change is on the disk within a moment; the file is written beside the old one, synced and then renamed. What a newer version adds to such a file is passed over by an older one, so going back stays possible.

**One file of a whole project** is an encrypted ZIP with everything of its folder. It is made beside the projects, opened again, compared, and waits two hours to be fetched. The way back goes through a folder of its own that becomes a project only when every file in it is the one that was listed. Both stop when a recording starts or when nobody waits for them any more; until then the answer sends a space every few seconds, because browsers give up on one that is silent. What is visible in such a file without its password is in [security.md](security.md).

## The library

A folder with the files as they came, and `list.json` with what people know about each: name, kind, style, tempo, maqam, model, licence, source. A tempo that stands in the name of a file is taken from there; nothing else is guessed. The same file is not kept twice. What is removed stays in a folder of its own.

## KORG

KORG's files are kept as they came, each with its size and SHA-256. The program does not read or change their inside. What it knows about folders, names and models comes from KORG's manuals, listed in [compatibility.md](compatibility.md). A new set is made of whole bank files.

Rhythms leave as standard MIDI files in the form that the manuals give for "Import SMF": format 0, bass on channel 9, drums on 10, percussion on 11, accompaniment on 12 to 16, and markers such as `v1cv1`.

## Releases

The recording studio has its own version, its own branch and its own releases. It never updates itself. `install.sh` keeps the versions side by side, refuses while a recording runs, and goes back when the new version does not start. The disc with both studios is built by GitHub Actions and installed there on two virtual computers before it is published as a preview.

## Left out on purpose

- No writing into an instrument over MIDI, and no firmware.
- No reading of KORG's protected or undocumented formats.
- No cloud and no reports. The program contacts no other computer.

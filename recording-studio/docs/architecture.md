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
  pages -- "HTTPS: commands. A line of its own: meters, keys" --> studio
  studio -- "JSON lines" --> engine
  engine -- "24-bit WAV" --> disk
  studio --> disk
  engine <-- "Core Audio, ALSA, WASAPI" --> card
  engine <-- "Core MIDI, ALSA, WinMM" --> korg
```

**No recorded sound passes through the browser.** It sends commands and receives numbers for the meters. Closing it changes nothing in the studio.

The meters and the keys go over a WebSocket. Some versions of Safari on an iPad open none to a studio whose certificate nobody signed, although its warning was accepted; that of iPadOS 26.5 does. A page that gets no socket hears an answer that never ends instead (server-sent events), and says with requests which keys are pressed.

A file of the library, a sound and a few notes are heard on the device that shows the page. The page opens the way for them in the moment of the press, and not when the studio has answered: Safari lets a sound begin only then. It also says that they are played back, or an iPhone and an iPad that are switched to silent would keep quiet.

## Two processes

The studio process keeps the projects and answers the browser. The engine process does nothing but sound. If the engine falls, the studio starts it again, and what was recorded until then is found through a journal, `recording.json`, that is written before every recording. The driver of a card may also hold the engine up for good. When it has said nothing for fifteen seconds, the studio ends it and starts another one, and whoever chooses another card in the meantime gets it after three. A card that does this twice in a row is opened again only when somebody asks for it. On a Mac an engine loses its MIDI for good when the service of macOS behind it falls, or ends just when the engine asks for it, because macOS gives the next one only to another program. The studio then starts another engine as soon as nothing plays or is recorded and nobody has touched anything for three seconds. If the studio process ends, the engine sees that its input has closed, finishes the recording and ends too.

**On a Mac** the studio process is an application as well. Opened with a double click it has no terminal, so what has to be said and done at that computer is in a small window: the address, the setup code, the switch that opens the studio to the network, and why nothing is heard when macOS blocks the microphones. Everything else stays in the browser, as elsewhere. The window looks at the studio four times a second and never holds it up. Quitting ends the studio in the same way as a service is ended, after asking when something is being recorded. While music plays and while something is recorded, exported or copied, the application tells macOS not to go to sleep, because everybody may be at a tablet. The switch does not disturb whoever works in the browser of the same Mac: there the studio stays at `http://localhost:8490`, and it hears by the first byte of every connection whether somebody speaks encrypted, which everybody else has to.

**On Windows** there is the same window, made of the system's own parts, and an icon beside the clock. Closing the window hides it, and its button ends the studio, after asking when something is being recorded. There are two files: `GeekNet Recording.exe` is opened with a double click and has no terminal, and `geeknet-recording.exe` is the same program for the engine and for whoever types commands. When somebody signs out of Windows, or it restarts, the studio asks for the moment that it needs to put the recording away. The installer and the removal ask the studio to end in the same way, and when whoever records there chooses to go on, nothing is changed.

## Inside the engine

The sound card calls two functions in threads of its own: one brings what the microphones heard, one asks for what the headphones play. They never wait, allocate memory or touch a disk. Rings without locks connect them with the rest:

```mermaid
flowchart LR
  tape[Reads the disk ahead] -- 2 seconds --> out[Output call: tracks, keys, band, mixer]
  out --> phones[Headphones]
  mic[Microphones] --> in[Input call]
  in -- 30 seconds --> writer[Writes 24-bit WAV]
  in -- monitoring --> out
```

When the singer's headphones have outputs of their own, every track goes through the mixer once and is then added to two mixes, so that the second one costs little. Both come out equally late, and a singer who hears either is recorded in the right place. The microphone at the desk is added at the very end, after everything that a recording or an export takes.

A disk that stands still for up to half a minute costs nothing. With very many inputs less of it waits, so that it does not fill the memory, but never under ten seconds. After that the missing part becomes silence of the same length, so that everything that follows stays in place, and the studio says so.

**Placement.** Every call carries the time at which its first frame was at the microphone, or will be at the headphones. A recording is placed by these times, not by the moment at which the computer got the sound. A cable from output 1 to input 1 measures what a card does not tell, once for each card, rate and buffer.

**When a card loses frames**, its own clock tells how many. They become silence in the recording, and the song skips the same time, because the singer did not stand still. A card that runs empty can also throw away sound that it had been given already. That part was never heard, so the music waits for as long, and what follows stays with the voice.

**The clock for a KORG** has 24 ticks in a beat. The output call counts them and says for each when it will be heard, and a thread of its own sends it at that moment. So the KORG plays together with what is heard, however long the buffer is. Where a song begins, jumps or goes around, the KORG is told the place first.

**On Linux** the program asks ALSA what each card can really do, puts both directions on one clock (cpal counts each from its own start), runs the two threads with real-time priority and keeps the engine's memory from being swapped out. When no one has chosen a card, a card that was plugged in and has both inputs and outputs comes first, and the loudspeakers of a screen last.

**On a Mac** the program listens to Core Audio and Core MIDI, which tell when a card or an instrument comes and goes. With every call Core Audio says when the card brought the first frame, or will take it. The studio adds only how long the sound takes inside the card, and asks the card for that when it is open. Any other program there may change the rate of a card at any time. Then the studio keeps what was recorded until that moment, sets the rate back and opens the card again. When no one has chosen a card, the same kind comes first as on Linux. Without one the studio takes what macOS itself uses, but never a microphone in the air, such as that of earphones or of an iPhone, unless somebody chooses it.

**On Windows** the program shares the card with other programs, which takes longer. Windows changes the rate of what is heard to any card's, but an input works only at the rate that is set in Windows. When that is another one than the song's, the song is heard without the microphone, and the studio says which rate to choose. It also says when Windows itself keeps programs away from the microphones. Windows tells when a card comes, goes or is set to another rate, and then the studio looks at it again. When no one has chosen a card, the same kind comes first as on Linux, and never a microphone in the air. Windows never says that sound was lost at the loudspeaker, so the studio sees it by the clock of the card.

### Which way to the card

| | Choice | Why |
| --- | --- | --- |
| Linux: ALSA | Used | It is a part of the kernel, tells what the card can really do, and nothing stands between it and the program. One program has the card at a time |
| Linux: PipeWire | Not used | Good for a desktop on which several programs share a card. On Ubuntu it runs for a person who has signed in, and the studio's computer has no desktop and nobody signed in |
| Linux: JACK | Not used | Connects programs with each other. It would be another service that has to be set up and that holds the card, and the studio runs its plug-ins by itself |
| Mac: Core Audio | Used | The only way to a card there |
| Windows: WASAPI | Used | In every Windows, without a driver. The card is shared, so the rate of an input is the one that is chosen in Windows |
| Windows: ASIO | Not built | Shorter latency and all the inputs of larger cards. Its licence is an agreement with Steinberg or, [since October 2025](https://rekkerd.org/new-asio-open-source-license-paves-way-for-obs-partnership/), GPL 3 for the whole program. That is for the owner to decide |

## The mixer

The same code runs while playing and while exporting, so the exported file is what was heard. Each track: low cut, five-band equalizer, gate, compressor, de-esser, pan, volume, and how much of it goes to the shared reverb and delay. The mix: equalizer, compressor and a limiter that looks ahead. The delay of the limiter is taken into account when a recording is placed.

## Plug-ins

```mermaid
flowchart LR
  track[Track: the studio's own treatment] --> chain1["Process: the plug-ins of the track"] --> strip[Volume, pan, reverb and delay] --> mix[Mix]
  mix --> chain2["Process: the plug-ins of the mix"] --> limiter[Limiter]
```

Effects of the kinds CLAP and VST 3, and on a Mac Audio Units, are programs of other people, so none is ever loaded into the engine. The plug-ins of a track, or of the mix, run together in one process. The sound goes there and back through memory that both share. The call of the sound card never waits for it: a block that is not back in time is heard without the plug-ins and is counted. A process that falls, hangs or gives something that is no sound is started again with the last settings, and left out when it happens again and again.

- **Finding them.** Every file in the usual folders is opened by a process of its own that tries what is in it. Audio Units are the ones that macOS lists, its own among them. The result is kept, and only what is new or was changed is tried again. No file that was sent to the studio over the network is ever loaded.
- **Time.** A track with plug-ins is read ahead by as much as they are late, so that all tracks stay together. Some plug-ins say how late they are only after they have begun, so each chain runs a moment of silence first. The plug-ins of the mix are left out while something is recorded or an input is heard, because the singer would hear them late.
- **Settings.** What a plug-in says about its settings lies in the folder of the song, as the plug-in wrote it. So the song also opens on a computer that does not have the plug-in, and loses nothing there. Dragging a knob is one step to undo.
- **Dry and wet** is done by the studio, for each plug-in alike, with both sides equally late.
- **Export** runs the same processes, but waits for every block. A plug-in that does not work stops the export and is named: a song never goes out silently without it.

On Linux and on a Mac the process finds the memory by a name that only the engine told it, and that is gone as soon as both have it. On Windows nothing has a name: the engine gives the process its ends of the memory, of the bell that says when there is sound, and of the line for texts. Whatever a plug-in prints goes nowhere, so that it never comes between those texts.

## Copies on another computer

A thread of the studio process looks every ten minutes. When nobody has done anything for that long, and nothing plays, every project that changed since its last copy, and was not copied within the last 20 hours, becomes the same encrypted file that a person can make by hand. It goes to the other computer under a name that ends with `.part`, is read back from there, and gets its real name only when both are the same. Then the oldest copies of that project go. A copy that lacks a recording, because the disk lost it, ends with `incomplete.zip` and never takes the place of one that has it. The thread and what it starts have the lowest place at the processor, and all of it ends as soon as somebody records.

`backup/done.json` says which state of each project was copied, by the SHA-256 of its `project.json`. Once a day the studio also asks what is really there, so a copy that somebody removed is made again.

Ubuntu's `smbclient` speaks with the other computer. A mounted folder would need rights that the service does not have, and when the other computer goes away, every program that touches such a folder waits. A Mac opens the folder in the Finder, for the person who is signed in, and the studio writes into it as into any other.

## Tuning

The studio follows the height of one voice 100 times in a second, cuts it into notes and finds the maqam that fits them. What a person moves is a plan: a list of notes with how far each goes up, down or in time. From the plan and the untouched recording it makes a new file, always from the beginning, so ten corrections sound as good as one. The formants stay, so that the voice stays the same person. What is no note, such as a breath, is only moved.

## Keys and rhythms

Fourteen instruments and the drums are computed while they play. Nothing is a recording of an instrument, and nothing comes from KORG. Each of the twelve notes can be lowered by a quarter tone; thirteen maqams do it by themselves. The keys and the band can be recorded as tracks and need no correction for latency.

Besides them the keys play instruments, and the band plays drum kits, that people make from sounds of the library. Such an instrument is a list of zones: which sound, for which keys, how high it is, how loud and where. The engine gets the finished sounds before the first key is pressed, so nothing is read from the disk while playing.

## What was played

While the keys are recorded, the engine also writes down what comes to them: notes, pedal, bending, and how they were set, with their sound, their quarter tones and their volume. For a track that asks for it, it does the same with what a KORG sends. Beside the sound lies a MIDI file of the same name, written anew every second while something comes, and every ten seconds when there is very much of it, so that a power cut takes no more than that. Every note stands at the frame of the recording at which it is heard, in steps of about half a millisecond.

The page gets them as the notes of a rhythm, on the bars of the song. What comes back is computed with the same instruments that sound under a hand, into a new take of the same length, and the recording is never touched. An export and a mix take it like any other recording. For what a KORG played, whose sounds the studio does not have, every channel gets the sound that is nearest to its number in General MIDI.

## Projects

A folder for each song holds `project.json`, the takes (`T<track>-<number>.wav`, never changed after they were recorded), kept versions, and exports. Editing changes only the description: which part of which take is heard, where, and with which fades. 200 steps can be undone. Every change is on the disk within a moment; the file is written beside the old one, synced and then renamed. What a newer version adds to such a file is passed over by an older one, so going back stays possible.

**One file of a whole project** is an encrypted ZIP with everything of its folder. It is made beside the projects, opened again, compared, and waits two hours to be fetched. The way back goes through a folder of its own that becomes a project only when every file in it is the one that was listed. Both stop when a recording starts or when nobody waits for them any more; until then the answer sends a space every few seconds, because browsers give up on one that is silent. What is visible in such a file without its password is in [security.md](security.md). A file with notes in it asks for version 0.6.0 or later.

## The library

A folder with the files as they came, and `list.json` with what people know about each: name, kind, style, tempo, maqam, model, licence, source. A tempo that stands in the name of a file is taken from there; nothing else is guessed. The same file is not kept twice. What is removed stays in a folder of its own. The numbers of the files are in `numbers.json`, also those of files that were removed. An older version would lose them if they were in the list.

A sound can be shaped: start and end, loop, fades, level and pitch. What comes out is saved as a new sound, and the one that it was made of stays as it came. For the loop the studio looks for two places whose surroundings are alike, and blends one into the other.

## KORG

KORG's files are kept as they came, each with its size and SHA-256. The program does not read or change their inside. What it knows about folders, names and models comes from KORG's manuals, listed in [compatibility.md](compatibility.md). A new set is made of whole bank files.

Rhythms leave as standard MIDI files in the form that the manuals give for "Import SMF": format 0, bass on channel 9, drums on 10, percussion on 11, accompaniment on 12 to 16, and markers such as `v1cv1`. For models that take one part at a time every part is a file of its own.

A style that is in the instrument comes the same way, by its own "Export SMF". The editor opens such a file, and any other MIDI file, as a list of parts: a name, a metre, a length and notes. The page changes the list and the engine's side turns it into a file again. What the page does not show, such as the bending of a tone, goes along with its part. Listening is computed whole, with the instruments of the studio, and played by the browser, so the sound card and a recording that runs are not touched. Saving adds a new file to the library and leaves the one it came from.

Sounds, instruments and drum kits of one's own leave as WAV, as KMP with its KSF files, or as a SoundFont, with 16 bits and in the lengths and rates that the manual of the chosen model gives. They are written from the published descriptions of these formats.

## Releases

The recording studio has its own version, its own branch and its own releases. It never updates itself. `install.sh` keeps the versions side by side, refuses while a recording runs, and goes back when the new version does not start. The disc with both studios is built by GitHub Actions and installed there on two virtual computers before it is published as a preview. The studio for streaming on it is the version that GeekNet signed: GitHub makes its package once more, compares it with the one of the release, and checks the signature. With any other the disc is tried, but not published. Beside it lies the recording studio alone, for computers that have it already.

## Left out on purpose

- No writing into an instrument over MIDI, and no firmware.
- No reading of KORG's protected or undocumented formats.
- No cloud and no reports. The program contacts no other computer.

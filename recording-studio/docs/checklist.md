# Master checklist

What the specification asks for, and how it stands on 24 December 2026, version 0.1.0.

- **Works**: built, and a test did it from end to end. Where the test ran is in [qa.md](qa.md).
- **Needs a device**: built, and tested as far as a computer without that device can. It is not called finished before it was tried on the real one.
- **In part**: some of it is missing, and the note says what.
- **Not built**: there is nothing yet, and the studio does not show it either.

## 1. Dashboard

| | State | Note |
| --- | --- | --- |
| Dark and light, Hebrew, Arabic, English, right to left | Works | Five color themes. Looked at in widths of 360, 768 and 1280 |
| Recording state, time, tempo, free disk, sound card, latency, processor and memory | Works | The latency is the way from microphone to headphones, by the card's own clock |
| Fixed tabs, no scrolling of the main page, size of text and buttons | Works | Three sizes |
| Two screens, tablet | Needs a device | The mixer and the keys open in windows of their own. Not tried with a finger on a real tablet |
| Roles: administrator, sound engineer, singer, listener | Works | With two-step verification for everybody |

## 2. Projects and recording

| | State | Note |
| --- | --- | --- |
| A project for each song, with client, date, notes, stage and versions | Works | An album has no level of its own; the search finds songs by name and client |
| Several tracks at once | Needs a device | Eight inputs for 30 minutes on a card made for tests. Up to 64 inputs and 48 tracks |
| Each track in its own file, the original always kept | Works | |
| Pause and go on | In part | Stop, and record again from the same place. That makes a new take |
| Solo, mute, arm, count-in, metronome | Works | |
| Loop recording, takes, choosing the best parts, only a marked part again | Works | |
| Waveform and timeline; split, move, trim, fade without changing the recording | Works | |
| Undo, redo, saving by itself, recovery after a power cut | Works | 200 steps |
| WAV with 24 bits at 44.1, 48 and 96 kHz | Works | Only what the chosen card says it can do is offered |
| Export of the mix and of each track as WAV, FLAC and MP3, with level and names | Works | |

## 3. Mixer and voice

| | State | Note |
| --- | --- | --- |
| Volume, pan, peak and RMS meters, equalizer, compressor, gate, de-esser, reverb, delay, limiter | Works | Each checked with signals of known size |
| Presets for a singer, bypass, comparing A and B | Works | |
| Dry and wet apart | In part | Reverb and delay are shared, and each track sets how much. The compressor has one knob |
| Hearing oneself | In part | Through the studio, with its latency. Direct monitoring is a knob on the sound card |
| The card's own levels: microphone gain, headphones | Needs a device | On Linux. Tried on the kernel's own test cards |
| A separate mix for the singer | Needs a device | On outputs of its own, from a card with four or more. Every track as in the mix, or as the singer likes; the singer may set it from a tablet. Mute and solo at the desk do not reach it |
| Talkback | Needs a device | A microphone at the desk, open while a button is held. It goes to the singer only, and enters neither a recording nor an export. An input that is recorded on a track is recorded as always |
| Correcting time and pitch, with maqams and quarter tones | Not built | Phase 4 |
| Plug-ins | Not built | Phase 4 |

## 4. KORG over MIDI

| | State | Note |
| --- | --- | --- |
| Finding the instrument, asking for model and firmware | Needs a device | With the standard identity request |
| Notes, controllers, program change, clock, start and stop | Needs a device | |
| Models and what fits together | Works | 26 models. All are marked "not tested" until one was. See [compatibility.md](compatibility.md) |
| Backup of the user data | Works | As SET folders or a ZIP from the USB stick, with a checksum for every file |
| Seeing which files will change; adding apart from replacing; confirming; going back | Works | On the files. Loading into the KORG is done on its own screen |
| Factory banks are not touched | Works | They are never copied into a new set |

## 5. Sounds, samples, rhythms

| | State | Note |
| --- | --- | --- |
| On-screen keys with quarter tones, 14 instruments, 13 maqams | Works | Asked for besides the specification |
| 14 rhythms with a band that follows the chords, and an editor for one's own | Works | Asked for besides the specification |
| Rhythm to MIDI and back, in KORG's form for Import SMF | Needs a device | It comes back here as it was. No KORG has loaded one yet |
| SET manager: keep, compare, build from chosen banks | Needs a device | With files made for tests. No real SET has been here yet |
| KST of the Pa5X | In part | Kept and unpacked as a backup. Building one is left to KORG's own tool |
| Library of sounds and styles with search, style, tempo, maqam, model, size and licence | Works | Sound, MIDI and KORG files up to 4 GB. A sound goes into the open song, a MIDI file becomes a rhythm |
| Listening to files | Works | On the device that shows the page |
| Editing samples: loop points, normalizing, pitch | Not built | In a song a sound can be cut, faded and moved |
| Which sound or sample a style needs | In part | The studio warns when banks come without the samples of their set. It does not look inside KORG's files |

## 6. Links

| | State | Note |
| --- | --- | --- |
| Links to KORG's own pages, no copies of packs | Works | |
| Everything else without the internet | Works | The program contacts no other computer |

## 7. Architecture and hardware

| | State | Note |
| --- | --- | --- |
| Local, without a cloud and without a paid Apple account | Works | |
| Engine apart from the pages; no recording through the browser | Works | |
| Ubuntu, with ALSA | Needs a device | Recorded through a virtual cable of the kernel, at most 4 frames away |
| Mac with Core Audio and Core MIDI | Needs a device | The code is checked for the Mac. Nobody has run it on one |
| Windows with WASAPI | In part | The code is checked for Windows. There is no installer. ASIO is not built |
| Gaps, buffers, latency | Works | |
| A folder for each project | Works | |
| Encrypted backup of a whole project, and bringing it back | Works | One file. The mix of the project that came back was the same, sample by sample |
| Putting that file on a QNAP | In part | A person puts it there. The studio sends nothing by itself |
| Updates apart from GeekNet Studio, not while recording, back to the version before | Works | Started by a person, never by itself |
| Roland, Pioneer and other mixers | Not built | Later, as the specification says |

## 8. Phases

| | State |
| --- | --- |
| 1: dashboard, engine, recording, mixer, projects | Built. Waits for a real sound card |
| 2: KORG MIDI, library, backup, one real device | Built. Waits for the Pa4X |
| 3: styles, SET, KST, more models | SET and rhythms are built, editing samples is not. Waits for the Pa4X |
| 4: advanced voice, several screens, installation | The installation and the windows are built. Correcting pitch and time is not |

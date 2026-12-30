# Master checklist

What the specification asks for, and how it stands on 30 December 2026, version 0.8.2.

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
| Two screens, tablet | Needs a device | The mixer and the keys open in windows of their own. A finger worked the studio on an iPad that a Mac computes; not tried on a real tablet |
| Roles: administrator, sound engineer, singer, listener | Works | With two-step verification for everybody |

## 2. Projects and recording

| | State | Note |
| --- | --- | --- |
| A project for each song, with singer or client, album, date, notes, stage and versions | Works | The list can show one album, and the search finds songs by name, singer and album |
| Several tracks at once | Needs a device | In real time through a cable made of software, eight inputs for 30 minutes on Linux and two on Windows: nothing was lost. GitHub's Macs are virtual and lose sound by themselves now and then, and what lay between two such holes was exactly in its place. Up to 64 inputs and 48 tracks |
| Each track in its own file, the original always kept | Works | |
| Pause and go on | Works | One button. It goes on exactly where the music stopped, also in the middle of a part that is sung again, and meanwhile everything can be heard and edited. During the count it goes back to where the recording would have begun. In a loop it only stops |
| Solo, mute, arm, count-in, metronome | Works | |
| Loop recording, takes, choosing the best parts, only a marked part again | Works | |
| What is played on the keys, as notes | Works | They are written down while their sound is recorded. A key that was already down when the recording began is heard in it, but is not among them. On the bars of the song each one can be moved, changed or removed, and heard. The studio plays them again into another take, and the recording stays as it was. They leave as a MIDI file, and one that comes back takes their place |
| Waveform and timeline; split, move, trim, fade without changing the recording | Works | |
| Undo, redo, saving by itself, recovery after a power cut | Works | 200 steps |
| WAV with 24 bits at 44.1, 48 and 96 kHz | Works | Only what the chosen card says it can do is offered |
| Export of the mix and of each track as WAV, FLAC and MP3, with level and names | Works | |

## 3. Mixer and voice

| | State | Note |
| --- | --- | --- |
| Volume, pan, peak and RMS meters, equalizer, compressor, gate, de-esser, reverb, delay, limiter | Works | Each checked with signals of known size |
| Presets for a singer, bypass, comparing A and B | Works | |
| Dry and wet apart | Works | Reverb and delay are shared, and each track sets how much. Every plug-in has a slider of its own for it |
| Hearing oneself | Needs a device | Through the studio, with its latency. Direct monitoring happens inside the sound card: where its driver lets a computer switch it, the switch is in the studio's settings, and otherwise on the card |
| The card's own levels: microphone gain, headphones, phantom power, which plug is recorded | Needs a device | Also from a tablet, as far as the card's driver offers them. On a Mac and on Windows they are the same ones that the system itself shows; Windows has one level for each input and each output. Tried on the test cards of Linux and of a Mac, and on the one of software on Windows |
| A separate mix for the singer | Needs a device | On outputs of its own, from a card with four or more. Every track as in the mix, or as the singer likes; the singer may set it from a tablet. Mute and solo at the desk do not reach it |
| Talkback | Needs a device | A microphone at the desk, open while a button is held. It goes to the singer only, and enters neither a recording nor an export. An input that is recorded on a track is recorded as always |
| Correcting time and pitch, with maqams and quarter tones | Works | The studio draws every note that was sung and names the maqam. One note or all of them move up, down and in time. The recording itself stays as it was. For one voice alone, not for a choir on one microphone |
| Plug-ins: finding them, trying each, order, settings with the song and under a name, bypass, dry and wet | Works | CLAP and VST 3 effects, and Audio Units on a Mac. 389 free ones of Ubuntu were found and tried, and 359 of them measured. 180 come with the installation. The 22 of macOS were found and tried on a Mac |
| Plug-ins that fall, hang or give nonsense | Works | Every chain runs in a process of its own. The sound goes on without it, and it is started again |
| Plug-ins on a Mac | Needs a device | Apple's own effects work there, in the studio's process and in one that macOS starts for them. The application is released only after that was tried. No plug-in of another company has been |
| Plug-ins that are paid for | Needs a device | They need their licence and mostly a Mac. The studio shows every knob that a plug-in reports, but not the window that the plug-in draws itself |
| VST 2, instruments as plug-ins | Not built | The free licence of VST 3 does not cover VST 2 |

## 4. KORG over MIDI

| | State | Note |
| --- | --- | --- |
| Finding the instrument, asking for model and firmware | Needs a device | With the standard identity request. A program that played the KORG answered it, through the MIDI plugs of Linux itself and through Core MIDI on a Mac. It may be switched on before the studio or after it. One button chooses both names that a Pa has over USB |
| Notes, controllers, program change, clock, start and stop | Needs a device | They went through the same plugs, also after these were pulled out and put back, and after a loose cable. Every tick of the clock leaves when its beat is heard |
| What a KORG plays, as notes | Needs a device | A track that asks for it keeps every note, controller and sound that the KORG sends while it is recorded. They are changed in the same way. The studio plays them with the nearest sounds of its own, and their MIDI file goes to the KORG for Song Play. Tried with a program that played the KORG |
| Models and what fits together | Works | 26 models. All are marked "not tested" until one was. See [compatibility.md](compatibility.md) |
| Backup of the user data | Works | As SET folders or a ZIP from the USB stick, with a checksum for every file |
| Seeing which files will change; adding apart from replacing; confirming; going back | Works | On the files. Loading into the KORG is done on its own screen |
| Factory banks are not touched | Works | They are never copied into a new set |

## 5. Sounds, samples, rhythms

| | State | Note |
| --- | --- | --- |
| On-screen keys with quarter tones, 14 instruments, 13 maqams | Works | Asked for besides the specification |
| 14 rhythms with a band that follows the chords, and an editor for one's own | Works | Asked for besides the specification |
| Editor for the styles that a KORG has: the order and the notes of Intro, Variation, Fill, Break and Ending | Needs a device | It opens the file that "Export SMF" writes, by its parts, and any other MIDI file. Notes, strengths, sounds, levels, metre, bars, and new parts as a copy of another one. It adds no music by itself. The file goes back with the steps of the manual. Tried with files made for tests in KORG's form, not with one that came from a KORG |
| Rhythm to MIDI and back, in KORG's form for Import SMF | Needs a device | It comes back here as it was. As a whole, or part by part for the models that take no more, each with the steps of its manual. No KORG has loaded one yet |
| SET manager: keep, compare, build from chosen banks | Needs a device | With files made for tests. No real SET has been here yet |
| KST of the Pa5X | In part | Kept and unpacked as a backup. Building one is left to KORG's own tool |
| Library of sounds and styles with search, number, style, tempo, maqam, model, size and licence | Works | Sound, MIDI and KORG files up to 4 GB. A number is never given twice. A sound goes into the open song, a MIDI file becomes a rhythm or opens in its notes |
| Listening to files | Works | On the device that shows the page |
| Editing samples: start and end, loop points, fades, normalizing, pitch | Works | The studio finds the pitch and a place where the loop is not heard. The original stays |
| Instruments and drum kits of one's own from the library | Works | Asked for besides the specification. With the maqams and quarter tones, and the band plays the kit |
| One's own sounds as files for a KORG: WAV, KMP with KSF, SoundFont | Needs a device | By KORG's manuals, for ten kinds of models. Other programs read the files as they should. No KORG has loaded one yet |
| Which sound or sample a style needs | In part | The studio warns when banks come without the samples of their set. It does not look inside KORG's files |

## 6. Links

| | State | Note |
| --- | --- | --- |
| KORG's own pages, each with its models, licence and what it fits; no copies of packs | Works | Can be filtered by model. Looked up on 24 December 2026 |
| Everything else without the internet | Works | The program contacts no other computer, except the one for the copies when an administrator turns them on |

## 7. Architecture and hardware

| | State | Note |
| --- | --- | --- |
| Local, without a cloud and without a paid Apple account | Works | |
| Engine apart from the pages; no recording through the browser | Works | |
| Ubuntu, with ALSA | Needs a device | Recorded through a virtual cable of the kernel, at most 4 frames away. Why not JACK or PipeWire is in [architecture.md](architecture.md) |
| Mac with Core Audio and Core MIDI | Needs a device | The application is released only after all tests have passed on a Mac of GitHub, with the test card, and another program has worked with its window there. Since 30 December that was also a Mac with Apple silicon, an M1, with macOS 15 and 26, and there too a recording lay exactly where the music was heard. No person has opened it yet |
| Windows with WASAPI | Needs a device | The installation file is released only after all tests have passed on Windows computers of GitHub, where another program has also installed it, worked with its window and removed it, all with the mouse. There it recorded in its place through a sound card made of software, 32 ms late with a buffer of 1024. No person has opened it yet, and no real card or microphone was tried. ASIO is not built |
| Gaps, buffers, latency | Works | |
| A folder for each project | Works | |
| Encrypted backup of a whole project, and bringing it back | Works | One file. The mix of the project that came back was the same, sample by sample |
| Copying it to a QNAP | Needs a device | Off until an administrator turns it on. Then every project that changed goes there once a day, when nobody works, and is read back and compared. Tried with a file server of Linux (Samba), not with a QNAP yet. On a Mac and on Windows it is any folder that the person who is signed in can open |
| Bringing a whole project back from there | Works | Also on a new studio. The project and its mix were the same, sample by sample |
| Updates apart from GeekNet Studio, not while recording, back to the version before | Works | Started by a person, never by itself. A song from 0.2.0 opens in 0.1.0 with every recording; if it is changed there, its plug-ins are forgotten |
| Roland, Pioneer and other mixers | Not built | Later, as the specification says |
| Licences of everything inside | Works | In the settings, under "About", and in `web/licenses.txt`. A test compares the list with what is built in |

## 8. Phases

| | State |
| --- | --- |
| 1: dashboard, engine, recording, mixer, projects | Built. Waits for a real sound card |
| 2: KORG MIDI, library, backup, one real device | Built. Waits for the Pa4X |
| 3: styles, SET, KST, more models | Built, except making a KST and looking inside KORG's files. Waits for the Pa4X |
| 4: advanced voice, several screens, installation | Built, plug-ins included. Waits for a real card, a tablet, a Mac and a computer with Windows |

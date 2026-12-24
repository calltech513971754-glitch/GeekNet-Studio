# QA report

As of 24 December 2026, version 0.1.0.

**No real sound card, microphone, KORG or Mac has been tried yet.** Everything below ran on computers of GitHub and on a developer's computer without sound. The sound cards were these three:

- **The test card**, a part of the program that only tests turn on. Its input hears its output, as with a cable, and another input counts every sample, so that a single missing one is noticed.
- **The cable of the Linux kernel** (snd-aloop) in a small virtual computer. It goes through ALSA like a real card.
- **The built-in card of a virtual computer** (HDA), on the installed disc.

## What the specification asks for

| Test | Result |
| --- | --- |
| 1. Several channels for 30 minutes without losing a sample, and the latency | Eight channels, 30 minutes of sound: every sample there. The test card runs faster than time for this, so it says nothing about heat or wear. Latency on the cable: 17 ms with a buffer of 256, 44 ms with 1024 |
| 2. Tracks in time, record, play, undo, redo, export | A recording lies at most 4 samples (0.1 ms) from where the music was heard, with both buffers and at 44.1 and 48 kHz. Export in WAV, FLAC and MP3, as a mix and as tracks |
| 3. Crash, full disk, card pulled out, KORG pulled out, bringing a backup back | The program was killed, the engine alone was killed, and the virtual computer was reset, each while recording: the recording was there until its last second. The card was pulled out while recording: the recording is kept, and the card works again when it is back. A full disk stops the recording and says so. A project was put into its encrypted file, removed and brought back: the mix was the same, sample by sample. KORG: only its files |
| 4. MIDI out and back; the model | A rhythm goes to a MIDI file and comes back the same. The question for the model is sent and its answer is understood, but no instrument has answered yet |
| 5. SET and KST | With files that only look like KORG's: backup, comparison, a new set, warnings for other models, factory banks refused |
| 6. Permissions, uploads, paths, ZIP traps, secrets, network, updates | See [security.md](security.md). An update that works, one that does not and goes back by itself, and one that is refused while recording |
| 7. Right to left, menus, sizes of the screen, shortcuts, speed, quality of the sound | Every page in three languages at three widths, used with mouse and keyboard. The equalizer, dynamics, reverb and limiter were measured against what they should do. How it sounds to an ear is for the person to say |

## What was run

| | Where | |
| --- | --- | --- |
| `cargo test` | Linux | 54 tests of the engine, mixer, keys, files, library, KORG sets and sign-in |
| `cargo test -- --ignored` | Linux | The 30 minutes |
| `tests/test_whole.py` | Linux | 37 tests of the whole program through its own address, as people and strangers use it |
| `tests/soundcard.py` | A small virtual computer with Ubuntu's kernel | The cable at two rates and buffers; measuring; a computer that stands still for 0.4 seconds; the card's own levels; the card pulled out and put back |
| `tests/installation.py` | A computer of GitHub | Installing as a service, updating, going back, falling and starting again |
| `iso/try.py --recording` | Two empty virtual computers, one with UEFI and one with BIOS | Installing both studios from the disc without a network, recording 30 seconds, and a power cut while recording |
| By hand in a browser | Chromium | Dragging, cutting, looping, users, KORG, keys, library, a project to its file and back, a lost connection |

## Faults that these tests found, all corrected

- On Linux the program chose a card that exists only in software and claimed 64 inputs, its two directions ran on different clocks, and its threads had no priority. 30 seconds became 42.
- When the computer stood still while recording, everything after that lay too late by the length of the pause.
- The latency on the screen was wrong on Linux.
- The first drag of a clip on a track that was not chosen did nothing.
- After choosing another backup, a new KORG set was refused.
- A refused new song closed the one that was open.
- A rhythm came back from its MIDI file with some of its strokes changed.
- A lost connection was shown for only six seconds.
- The name of the song could be read in the encrypted file of a project without its password.
- A track with a long Hebrew name could not be exported.
- A backup of a very large project would have been given up by Safari after a minute, and by Firefox after five.
- A song that was opened showed the time at which the song before it had stopped.
- On the page of the song the mixer was partly under the edge of the screen when there were more than four tracks.
- A fader that was moved and at once put back from elsewhere went on showing the old place.
- On an Intel Mac the program could not be linked.
- Settings written by a newer version would have kept an older one from starting, after going back to it.

## What only a real device can tell

In this order, because each depends on the one before:

1. **The sound card on the studio's computer.** Record 30 minutes with all inputs. Look for "skipped" in the notes. Measure the latency with a cable.
2. **A singer** with headphones: is the delay comfortable, and does the voice sit on the beat?
3. **The Pa4X.** Save everything to a SET first. Then: does the studio find its model over USB? Does Import SMF take a rhythm? Does a new set with one user bank load, and is everything else still there?
4. **A Mac mini M4**: opening the application, the question for the microphone, the same as 1.
5. **A tablet** as a second screen, with fingers.

Until then the studio itself says "not tested" for every KORG model.

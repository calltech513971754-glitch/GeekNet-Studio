# Screens

The pages follow GeekNet Studio: the same colors, letters and icons, right to left in Hebrew and Arabic. Time runs from left to right in every language.

```mermaid
flowchart TD
  setup[First administrator, with the code from the computer's screen] --> signin
  signin[Name and password] --> code[Code from an authenticator app] --> projects
  projects[Projects: search, new, open, versions] --> song
  song[Song: tracks, timeline, panels] --> export[Export]
  song --> panels["Panels: track, clip, takes, tuning, mixer, master"]
  panels --> played[Notes of a recording: heard, changed, put into the song]
  panels --> plug[Knobs of one plug-in, under the song]
  projects --- keys[Keys: instruments, maqams, quarter tones, band, rhythm editor]
  keys --> notes[Notes of a rhythm: parts, tracks, notes, strengths]
  projects --- library[Library: search, listen, add to the song, describe]
  library --> sample[Sound: start, end, loop, pitch]
  library --> instrument[Instrument or drum kit: which keys play which sound]
  sample --> forkorg[Prepare for a KORG, by model]
  instrument --> forkorg
  library --> notes
  notes --> forkorg
  projects <-- encrypted files --> elsewhere[(QNAP or external disk)]
  projects --- korg[KORG: connection, backups, building a SET, rhythms, models, official sources]
  korg --> notes
  projects --- settings[Settings: sound card, MIDI, look, password, backup, users, activity]
  song -. second screen .-> mixer[Mixer in its own window]
  keys -. tablet .-> keyswindow[Keys in their own window]
```

## A computer

```
┌──────────────────────────────────────────────────────────┬────────┐
│ name of the song · client · rate        undo  add  export │        │
├───────────────────────────────────────────┬──────────────┤ Projects│
│ 00:00     00:04     00:08     00:12       │              │ Song   │
│ ▁▂▅▂▁▂▅▂▁▂▅▂▁▂▅▂▁                         │ track  ○ M S │ Keys   │
│ ▁▃▆▃▁▃▆▃│                                 │ track  ● M S │ Library│
├───────────────────────────────────────────┴──────────────┤ KORG   │
│ track │ clip │ takes │ tuning │ mixer │ master             │        │
│ level        equalizer        voice        compare        │Settings│
├──────────────────────────────────────────────────────────┤ Guide  │
│      record  play  stop    00:04.048    loop  click  count │        │
└──────────────────────────────────────────────────────────┴────────┘
```

**Tuning** draws the voice over the lines of the maqam: every note that was sung is a bar, and it is dragged up, down or sideways. **A sound** shows its wave with handles for the start, the end and the loop. **An instrument** shows the keys and over them the sounds, each with two edges to drag. **The notes of a rhythm** stand on lines, a line for each key or drum, with the tracks at their side, the parts above and the strengths below: a press adds a note or removes it, and dragging moves it. **The notes of a recording** stand in the same picture, on the bars of the song. Where the keys had quarter tones the names of the lines say so, and while the song plays its line goes through the notes too. **A plug-in** shows what it reports, in the groups that it names: sliders, switches and lists. Its own window, with its own drawings, is not shown.

On a phone the rail becomes a row on top, and the panels stand one below the other. A singer sees no tools for editing, but may set what is in the headphones; a listener only listens.

## Keyboard

| Key | On the page of the song |
| --- | --- |
| Space | play and stop |
| R | record |
| P | pause the recording, and go on |
| Home | to the beginning |
| S, Delete | split the clip, remove it |
| Ctrl Z, Ctrl Shift Z | undo, redo |
| L, C | loop, click |
| T, held | speak to the singer |
| + − | larger, smaller |

On the page of the keys, the letters A to L play notes.

| Key | On the page of the notes, of a rhythm or of a recording |
| --- | --- |
| Space | listen to the part, and stop |
| B | pen, or choosing |
| ← → ↑ ↓ | the note before or after, and a tone up or down. With Alt a note moves in time, with Shift it gets longer or shorter, or goes an octave up or down |
| Enter, Delete | a new note, no note |
| Q | snap to the grid |
| Ctrl A, C, X, V, D | choose all, copy, cut, paste, once more |
| Ctrl S | save as a new rhythm, or put the notes of a recording into the song |
| Alt, held while dragging | without the grid |

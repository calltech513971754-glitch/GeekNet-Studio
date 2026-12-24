# Screens

The pages follow GeekNet Studio: the same colors, letters and icons, right to left in Hebrew and Arabic. Time runs from left to right in every language.

```mermaid
flowchart TD
  setup[First administrator, with the code from the computer's screen] --> signin
  signin[Name and password] --> code[Code from an authenticator app] --> projects
  projects[Projects: search, new, open, versions] --> song
  song[Song: tracks, timeline, panels] --> export[Export]
  song --> panels["Panels: track, clip, takes, mixer, master"]
  projects --- keys[Keys: instruments, maqams, quarter tones, band, rhythm editor]
  projects --- library[Library: search, listen, add to the song, describe]
  projects -- encrypted file --> elsewhere[(QNAP or external disk)]
  projects --- korg[KORG: connection, backups, building a SET, rhythms, models, links]
  projects --- settings[Settings: sound card, MIDI, look, password, users, activity]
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
│ track │ clip │ takes │ mixer │ master                      │        │
│ level        equalizer        voice        compare        │Settings│
├──────────────────────────────────────────────────────────┤ Guide  │
│      record  play  stop    00:04.048    loop  click  count │        │
└──────────────────────────────────────────────────────────┴────────┘
```

On a phone the rail becomes a row on top, and the panels stand one below the other. A singer sees no tools for editing, but may set what is in the headphones; a listener only listens.

## Keyboard

| Key | On the page of the song |
| --- | --- |
| Space | play and stop |
| R | record |
| Home | to the beginning |
| S, Delete | split the clip, remove it |
| Ctrl Z, Ctrl Shift Z | undo, redo |
| L, C | loop, click |
| T, held | speak to the singer |
| + − | larger, smaller |

On the page of the keys, the letters A to L play notes.

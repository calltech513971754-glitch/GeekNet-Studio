# QA report

As of 26 December 2026, version 0.8.1.

**No real sound card, microphone, KORG, tablet or QNAP has been tried yet, and no person has opened the application on a Mac or on Windows.** Everything below ran on computers of GitHub and on a developer's computer without sound. The sound cards were these:

- **The test card**, a part of the program that only tests turn on. Its input hears its output, as with a cable, and another input counts every sample, so that a single missing one is noticed.
- **The cable of the Linux kernel** (snd-aloop) in a small virtual computer. It goes through ALSA like a real card, also like one that gives 24 bits in three bytes or in four, and like one with 18 inputs.
- **The built-in card of a virtual computer** (HDA), on the installed disc.
- **A cable for a Mac** (`tests/cable_mac.c`), written for this. macOS loads it like the driver of any card, and what is played comes back on its input, as late as the card says that it is.
- **A loudspeaker for Windows** ([Scream](https://github.com/duncanthrax/scream), a driver by other people). Windows lets a program there hear what goes to it.

## What the specification asks for

| Test | Result |
| --- | --- |
| 1. Several channels for 30 minutes without losing a sample, and the latency | Eight channels, 30 minutes of sound: every sample there. The test card runs faster than time for this, so it says nothing about heat or wear. Latency on the cable: 17 ms with a buffer of 256, 44 ms with 1024 |
| 2. Tracks in time, record, play, undo, redo, export | A recording lies at most 4 samples (0.1 ms) from where the music was heard, with both buffers and at 44.1 and 48 kHz. Export in WAV, FLAC and MP3, as a mix and as tracks |
| 3. Crash, full disk, card pulled out, KORG pulled out, bringing a backup back | The program was killed, the engine alone was killed or stood still, and the virtual computer was reset, each while recording: the recording was there until its last second. A card that never answered was left for another one. The card was pulled out while recording, 31 times in a row: every time the recording was kept, with the song in its place beside it, and the card worked again when it was back. On a Mac a card made of software did the same. A full disk stops the recording and says so. A project was put into its encrypted file, removed and brought back: the mix was the same, sample by sample. The same with a file server in place of the QNAP. The cable to it was cut while a copy was sent and while it was read back, it had no room, it refused the password, and it stood still: a broken copy never took the place of a whole one, and the next one went through. In a recycle bin like that of a QNAP, the old copies took no room. A MIDI plug that vanished from the virtual computer and came back was used again, without anybody choosing it anew |
| 4. MIDI out and back, also of what somebody recorded; the model | A melody on the keys, with a quarter tone, was recorded and kept as notes. Each stood at most 2 ms from its sound, in every round of a loop too, and they were there after the engine had fallen in the middle of it. Played again from its notes the melody sounded as before: the same pitches, and in every twentieth of a second as loud, within a decibel. A note that was changed was heard as it was changed. The MIDI file came back the same. A rhythm goes to a MIDI file and comes back the same. A style with two Chord Variations and an ending, made here in the form of KORG's "Export SMF", was opened in its parts, changed, heard, and written again in the form of "Import SMF". What nobody had touched was the same: notes, sounds, levels, metres and changes of tempo. At two MIDI plugs of a virtual computer, and at a Mac through Core MIDI, a program played the keyboard and the KORG: its notes were recorded at the right pitch, it answered the question for the model, got a sound, and followed the song, also when it was switched on after the studio. What it played on two channels while its sound was recorded was kept as notes, changed, and played again by the studio. No instrument has done so yet |
| 5. SET and KST | With files that only look like KORG's: backup, comparison, a new set, warnings for other models, factory banks refused |
| 6. Permissions, uploads, paths, ZIP traps, secrets, network, updates | See [security.md](security.md). An update that works, one that does not and goes back by itself, and one that is refused while recording |
| 7. Right to left, menus, sizes of the screen, shortcuts, speed, quality of the sound | Every page in three languages at three widths, used with mouse and keyboard. The equalizer, dynamics, reverb and limiter were measured against what they should do. How it sounds to an ear is for the person to say |

## Voice, sounds and plug-ins

| | Result |
| --- | --- |
| Finding what was sung | In a voice that was computed, with vibrato, slides and consonants, every note was found, at most 6 cents (hundredths of a semitone) and 0.03 seconds from where it is |
| Moving a note | It arrives within 3 cents, and its vibrato stays. What is not moved is the recording, bit by bit. Ten minutes of singing are ready again in less than 4 seconds |
| Instruments of one's own | The pitch that comes out of the keys is within 2 cents of what the maqam asks for, also a quarter tone lower |
| Files for a KORG | The tools of libgig and FluidSynth, written by other people, read the KMP, KSF and SoundFont files and found every sound, key and pitch. No KORG has |
| Finding plug-ins | 389 free ones of Ubuntu, 6 packages, in 4 seconds, all of them working |
| Their delay | 359 of them measured, one after the other, in an export. Every one that says it is late came out in its place, at most 2 samples away |
| Plug-ins that fall | A plug-in made for it falls, hangs, gives numbers that are no sound, or takes too long, also while recording. The recording has every sample, and the plug-ins come back with their last settings |
| With the installation | 180 effects work inside the service, with all its limits, and on both installed computers |
| Audio Units, the plug-ins of a Mac | All 22 effects that macOS brings were found, tried and worked, on macOS 15 and 26, in the studio's own process and in one that macOS starts for them. That one was killed: it was started again, with the knob where it was. The one that sends sound to another computer is left out |

## What was run

| | Where | |
| --- | --- | --- |
| `cargo test` | Linux, also on an ARM processor | 133 tests of the engine, mixer, keys and their notes, tuning, sounds, plug-ins, files, rhythms, copies, library, KORG sets and sign-in. A Mac has 9 more, for its Audio Units, the volumes of its card and its address |
| `cargo test -- --ignored` | Linux | The 30 minutes |
| `tests/test_*.py` | Linux, also on an ARM processor, and a Mac before its application is released | 96 tests of the whole program through its own address, as people and strangers use it. Those with a file server need Samba, so a Mac runs 88 of them, and 10 of its own: Audio Units, that the volumes of the card are the same as in macOS, a card that comes later and goes while it records, one whose rate another program changes, a loudspeaker that goes with its screen, and a keyboard and a KORG that come later, also with a loose cable |
| `tests/pages.py` | Chrome, Firefox and WebKitGTK, which has the engine of Safari, on Linux; there, with 0.6.3, also Chrome 109, the last one of Windows 7, and the engine of Safari 15.4, as an iPad of 2014 has it; Safari 27.2 on a Mac of GitHub with macOS 26, where it opens no window for the program that steers it, so that macOS itself moves the mouse and types (`tests/by_hand.py`) | Every page and its questions in Hebrew, Arabic and English, at the size of a computer, of a tablet, and of a phone, upright and lying: nothing is cut or lies on something else, no word is missing, no number stands on the wrong side of its word, and no page has a fault. A hand plays the keys, listens to a file and to an export, connects a KORG by both of its names, and gets the file and the steps of a rhythm for five of its models. It opens the file of a style, writes a note into it and takes it back, listens, adds a part, gets the steps back into the style, and saves it in the library. It opens the notes of what the keys recorded, writes one beside them, listens, puts them into the song, sees the line of the song go through them, and opens a file in their place. A second is at the same place in the ruler, in every track, in the notes of the tuning and under the line that moves. The faders can be seen whole at these sizes and follow a touch, and a question stays above the keyboard of a tablet. The screen stays on while a song plays, also when it was touched long before. In a new studio, only by what its pages say: the first administrator, the phone with the codes, copying the codes for a lost phone, a song, a voice that is recorded, and the band under it at the speed of its rhythm |
| `python3 licenses.py --check` | Linux | The list of licences against what is built in |
| `cargo test`, the same whole-program tests, and `tests/looped.py` | Windows Server 2025 of GitHub, before the installation file is released | 130 tests of the parts and 93 of the whole program: without those for a file server of Linux, but with copies that go to a shared folder of Windows itself, through its network, and with a plug-in that falls, hangs and gives nonsense. With a sound card made of software, whose loudspeaker a program there can hear: a recording lay at most 1 sample from where the music was heard, with both buffers, with 32 ms of latency at 256 and 42 at 1024. The engine stood still for 0.4 seconds, and what followed lay at most 80 samples from its place. The sound service of Windows was stopped while recording: what was sung until then was kept, and the card was used again when it was back. The level of the card was the same in the studio and in Windows, whichever of the two had changed it. Chrome showed every page in three languages |
| `tests/soundcard.py` | A small virtual computer with Ubuntu's kernel | The cable at two rates and buffers; measuring; a computer that stands still for 0.4 seconds, and a key after it whose note has to lie where it is heard; the card's own levels; the card pulled out and put back; three cards with other samples, one of them with 18 inputs; a keyboard and a KORG at its MIDI plugs, pulled out while a key is held, and out for less than a second while the song plays, as with a loose cable |
| `tests/desktop.py` | The same Windows, before the installation file is released. Also in Wine, which stands in for Windows on Linux, there with everything at 175% and 200% of its size as well | Another program installs the studio from that file as a person does, with the mouse, and reads its windows: the first setup with the code from the window, in the browser of that Windows; what the studio says when Windows blocks the microphones, and that it hears one as soon as they are allowed; the network switched on and off while somebody works in the browser and on another computer; the window closed, and opened from the Start menu and from the icon beside the clock; the question before a recording is ended; signing out of Windows while something is recorded; a second studio, which leaves the first one alone; a newer version installed in Hebrew while something is recorded, and while nothing is; the window in Hebrew and Arabic; and the removal in Arabic, after which every recording is still there |
| `tests/scanned.ps1` | The same Windows | The virus scanner of Windows looks at the installation file and at the program, with the newest list that Microsoft has at that moment. When it takes one of them for harmful, nothing is released |
| `tests/application.py` | A Mac of GitHub, before the application is released | Another program opens it as a person does, reads its window and presses its buttons: the first setup with the code from the window, what the studio says when macOS blocks the microphones and when it waits for an answer, the network switched on and off while somebody works in the browser of that Mac and on another computer, the window closed and opened, quitting while recording, a Mac that stays awake as long as something is recorded, a studio that runs already, Hebrew and Arabic |
| `tests/installation.py` | A computer of GitHub | Installing as a service, updating, going back, falling and starting again, and the plug-ins and the copies to a file server inside the service. Another service of the same computer, which Ubuntu wants to start anew, goes on meanwhile, and an update of Ubuntu that runs already is waited for. By hand it was also added to a computer that streams, installed from the disc of 24 December: the stream's service went on |
| `iso/try.py --recording` | Two empty virtual computers, a new one with UEFI and Secure Boot and an old one with BIOS | The boot menu and the first page of the installer, as a person sees them. Installing both studios from the disc as a USB stick, the new one without a network, the old one with internet, from where newer packages come. The first setup while the computer's clock is two hours off, recording 30 seconds with a plug-in on the voice while the lid of the computer is closed, an update of Ubuntu while it records, and a power cut right after a sound and a backup of a KORG came in. With the disc as a DVD, and as a stick that holds its files like the one that Rufus writes, it was tried too. So was a computer that has only Wi-Fi, by hand, with a card and a network that the kernel pretends: the installer found the network, and after both of its first starts the studios opened over it, also with a fixed address. Computers that were not empty were tried as well: one that the disc of 24 December had installed and one with the partitions of Windows, each as a new and as an old computer, and a new one with two disks |
| By hand in a browser | Chromium, at 1440, 768 and 360 wide, with a mouse and with a finger | Dragging, cutting, looping, tuning, sounds, instruments, the notes of a rhythm, plug-ins, users, KORG, keys, library, a project to its file and back, setting up the copies and bringing one back, a lost connection |
| A finger on an iPad that a Mac computes | A Mac of GitHub, Safari of iPadOS 26.5, an iPad Air of 11 inches | Lying: coming in through the warning of the certificate, signing in with a password and a code, drawing a finger over the keys with sound, talking to the singer as long as the button is held, playing and stopping with sound, moving a fader that is seen whole, listening to a file, adding a note to a rhythm on the page of the notes, moving another one, listening to it and saving it as a new rhythm, opening the notes of what was played in a recording, taking one away, listening, and putting them into the song, and making a new song with its question above the keyboard of the iPad. Upright: the song with its mixer, the keys, the KORG and the settings, looked at. Safari refuses to keep the screen on before the first touch, and does it after one |
| By hand | Linux | A song with everything that is new in 0.2.0, opened, played, recorded and changed by 0.1.0, and opened by 0.2.0 again: every recording is there |
| By hand | Linux | A studio of 0.1.0 opened by 0.2.1: songs, takes, settings, users and library are there, and the exported mix is the same, sample by sample |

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
- When a card ran empty and threw away sound that it had been given, the song went on without it, and lay before the voice by as much from there on.
- A card that was put back was missing from the list for a moment, and choosing it was refused.
- Limiters and other plug-ins that say how late they are only after a while made their track come out late in an export.
- Plug-ins with choices, such as the kind of a filter, could be set to the first and the last choice only.
- The licences of the libraries inside the program did not come with it.
- At the beginning of a song a KORG that follows its tempo was told to go on instead of to start, and its ticks came earlier than the beat by the length of the buffer.
- On a phone the button for the export lay behind the edge of the screen, and some buttons were too low for a finger.
- A recording that was paused or stopped during the count before it left a take with nothing but the count in it, and the next one began inside the count, or at the beginning of the song. What had been recorded there before was still kept as a take, but not heard.
- When a recording of a project was missing from the disk, the encrypted file was made without it, and nobody was told.
- A recording that was paused went on from where its file ended, and not from where the music had stopped. That was a few hundredths of a second later, and more than a second on a computer that had stood still. GitHub's busy Mac showed it.
- A song that was changed while it played could go on one buffer too early.
- When the music broke off while recording, because the computer did not read it in time, only the singer knew.
- An installation without the internet stopped, also when nothing was missing.
- Opened with a double click on a Mac, the application showed its setup code nowhere, so nobody could get past the first page. The tests had read the code from the terminal that started it.
- The window of the application on a Mac waited for a picture that macOS keeps of every application. On GitHub's busy Mac it came minutes later, or not at all, and until then there was no window and no way to quit.
- A page on a tablet that had its line for the meters and the keys open would have kept it after the network was switched off.
- A sound card that another program held was reported with a code instead of words.
- When a Mac let tablets in, its own browser had to come with encryption as well. The page that was open lost the studio, and Safari warned of the certificate.
- The window of the application on a Mac went on showing the old address for tablets after the Mac had come to another network.
- On an ARM processor with Linux the program could not be built.
- Some versions of Safari on an iPad open no WebSocket to a studio whose certificate nobody signed. The page would have said there that the studio cannot be reached, with no meters and no keys.
- A key that was held when its page lost the studio went on sounding, a sound of the studio's own for half a minute and a sample that goes round until somebody silenced it.
- In a song with plug-ins on forty tracks it still did when a tablet lost its network, and the microphone at the desk stayed open. The studio had more to send than the line to the tablet holds, waited there, and did not look after what the tablet had held.
- A violin, a ney or strings broke off after 30 seconds, also under a hand that held them. A singer may improvise over one tone for longer than that. Now they sound for as long as they are held, and what is held ends when its keyboard is pulled out, when another one is chosen, and when the keys are divided anew.
- A finger that stayed on a button of a tablet for a moment marked the word on it.
- An application on a Mac that was ended before somebody had answered whether it may hear the microphones took ten seconds to go. The engine waits for that answer as well and does not notice the end.
- On a computer without a microphone, such as a Mac mini, a new track offered no input and did not say why, and recording told people to choose one that was not there.
- A line that broke without a word, as when a tablet leaves the network, was noticed only when the browser gave up. Now it takes ten seconds.
- The studio's certificate counted for twenty years and did not say what it is for. Apple's devices ask for both.
- Safari on a tablet would have enlarged the page whenever a field was touched, because its letters were small.
- Between Hebrew and Arabic words "90 Hz" read "Hz 90", and so did the sample rates of a new project and the levels of an export.
- In Firefox the sliders were nearly white on the dark pages.
- With a finger the sliders lay too close to each other, and on an upright tablet those of the keys were as short as a fingertip.
- An export could put a track in the wrong place when one of its plug-ins says only while it works how late it is, and the computer was busy at that moment or the plug-in slow at first. GitHub's busy Mac showed it.
- A sound card whose driver never answers held the engine up for good. No other card could be chosen, and nobody was told. A Mac with macOS 26 showed it.
- After a moment in which the whole computer stood still, the studio could take a card for lost that was still there, and end the recording.
- The volume of the metronome and the count before a recording were forgotten when the studio was switched off.
- An export that a plug-in ended with numbers that are no sound did not always say which plug-in it was, on a busy computer.
- A keyboard or a KORG whose cable was loose for a moment stayed silent and heard nothing, although the studio showed it as connected. The computer had made a new plug of it with the same name.
- A Mac showed only the keyboards and the KORG that were there when the studio began. One that was switched on later was never found, and one that was pulled out was still shown as connected. macOS tells such news only to a program that listens for them.
- On a Mac a sound card that was plugged in later was found only when somebody pressed the button for it. Now it is there by itself, as on Linux.
- On a Mac the clock for a KORG was uneven. Its ticks are 21 milliseconds apart, and up to one in six came more than 8 milliseconds early or late.
- On a Mac a keyboard or a KORG with a loose cable stayed silent when it came back under the number that it had before, as real ones do. The studio saw the same number and took it for the same connection.
- When another program on a Mac changed the sample rate of the card, the studio said that the card was disconnected and asked to check the cable.
- When nobody had chosen a card and the screen of a Mac went to sleep, the studio warned that the sound card was lost. It was the loudspeaker of the screen.
- On a Mac the studio could open the microphone of earphones or of an iPhone by itself. The earphones then sound like a telephone, and an iPhone belongs to somebody.
- The list of licences lacked the libraries that only a Mac or Windows needs, when it was a library of Linux that asked for them. It was made for one system after the other, and a library that was there already was not looked into again.
- When the sound card lost something while recording, the studio blamed the disk as well and advised a faster one. GitHub's busy computer showed it on the installed disc, where it was first taken for the disk here too. Now the disk is blamed only for what it was too slow for, and half a minute may wait for it instead of ten seconds.
- With a VPN on, the window on a Mac gave tablets the address of the tunnel, where they cannot reach it. On a network without a way out it gave none.
- The keyboard of an iPad covered the lower part of a question, with the button that answers it. A finger on a computed iPad showed it.
- On an iPad that lies, the faders of the mixer were cut off at their lower end. On a phone that lies there was hardly room for them or for the tuning, and the row that plays took two lines.
- With more tracks than the screen holds, a browser with a scroll bar that takes room showed the tracks 10 points beside the ruler, in Hebrew and Arabic.
- In the engine of Safari a long name of a track pushed all tracks 19 points beside the ruler, where the bar for scrolling takes room, as on a Mac with a mouse. GitHub's Macs have no mouse and never showed it. WebKitGTK did.
- The pages to sign in and to set up a new studio moved down by 7 percent of their window, and nothing was there.
- A finger that was held beside the keys marked the heading above them.
- An exported file had the seconds since 1970 in its name. Now it has the date and the time, as the clock of the studio's computer shows them.
- The left half of the keys was silent as long as no band played, on the screen and on a keyboard. Half a piano would have been missing from a recording. Now it sounds until the band begins.
- With the keys transposed, the band went on in the old key.
- The steps for "Import SMF" on a KORG did not say that SHIFT is held. Without it the whole rhythm goes into one part of a style.
- A rhythm for a KORG had a Hebrew or Arabic file name, which its screen cannot show.
- Safari lets a page keep the screen on only after a touch. A tablet that shows the song to a singer, while somebody else presses the button, would have gone dark.
- The band played at the speed of the song, while its slider still showed the speed of the rhythm, and nothing said so. A walk through a new studio, only by what its pages say, showed it. Now the page says which speed it is, and one button gives the song the speed and the bars of the rhythm.
- A message covered some of the buttons for playing where they need two lines.
- On Windows the engine ended together with the studio when its window was closed, in the middle of a recording, and before the studio could put it away. What was sung was found again only when the program started the next time.
- On Windows, which never says that sound was lost at the loudspeaker, the music lay too late by as much, a third of a second after the computer had stood still.
- The notes of a take that was not heard in the song came into a new take that was not heard either, although the page said that they were in the song.
- Where there is no internet, nobody could get past the second step of the first setup when the clock of the studio's computer was wrong, as in one that had Windows before. The codes of the phone did not fit. A good clock goes wrong by a minute in some months as well, and would have locked everybody out. Now the studio learns the difference at the first setup, follows it, and says what its clock shows when a code does not fit.
- A laptop that was installed from the disc fell asleep when its lid was closed, also in the middle of a recording.
- When a computer from the disc started for the first time, Ubuntu wrote twenty lines of its own, most of them keys of SSH, over the screen that asks for the address and shows the setup codes. A person who installed it by hand would not have seen the question. They go to a log now.
- From its second start on, the screen of a computer from the disc showed no address, no setup code and no login, only the last lines of the start. The service that asks for the address, once, keeps the login away while it asks, and systemd left it out at every later start too. The studios themselves worked. Somebody who looked at a second start saw it. Now the trial of the disc reads the screen after the power cut.
- On a computer with two disks, one of which held an Ubuntu Server already, the studios on the other one had only 100 GB of it for their recordings. The installer leaves the rest of a large disk free, so the disc enlarges the volume at the end, but by the usual name, and that was the volume on the other disk. Somebody who read the installer saw it. Now the trial of the disc leaves the installer at its defaults and looks how much of the disk there is.
- Adding the recording studio to a computer that streams already started its studio for streaming anew. The packages that came along brought a newer library, and Ubuntu starts every service anew that uses such a one. Somebody who tried it on a computer from the disc of 24 December saw it. Now only what is missing is installed, and other services are left alone. When Ubuntu is installing its own updates at that moment, the installation waits instead of going on without the plug-ins.
- Whoever typed `geeknet-recording` on the studio's computer, to see what it can do, started a second studio with songs and a setup code of its own. The trial of adding it to a computer stood still there. Now it lists the commands.
- On a Mac a recording lay too early, by 46 milliseconds with a buffer of 1024 and by less with a shorter one, unless somebody had measured the latency. macOS tells with every call when the card brought the sound or will take it. The library in between took that for the moment of the call, and counted the buffer once more. The latency on the screen was too long by as much, and the ticks for a KORG came later than the beat by half of it. The cable for a Mac showed it, on GitHub's Macs with macOS 15 and 26. What was measured with an older version made up for the fault, so it is not used any more.
- When the power went within half a minute after the studio had been added to a computer, or brought up to date there, the studio did not start any more. The system keeps new files in memory for a while, and their names were on the disk already. A trial that cut the power one second after the installation showed it. Now the installation ends when all of it is on the disk.
- In the same way a sound for the library and a backup of a KORG were lost when the power went within half a minute after they came, although the studio had shown them. Songs and recordings were not. Now the studio shows them when they are on the disk, and the trial of the disc cuts the power right after both.
- On a Mac, a KORG that was taken out of the studio's connections in the middle of a song did not always hear that the clock stops, and stood waiting for it. When a program closes a connection at once, macOS now and then loses what it said last: 3 times in 400, and never once it had waited a moment. A test failed because of it, once, on a Mac of GitHub. The studio waits now before it closes.
- With some graphics cards, an NVIDIA RTX 40 or an older Radeon, the screen would have stayed black while installing from the disc. Their drivers take the screen first and look for their firmware after that, and the disc has it only for the installed computer. The source of Ubuntu's kernel showed it; there was no such card to try. Now the installer stays on the screen that the computer gives it.
- A computer whose network card is of 2024 or later, a Realtek 8125D or 8126, would have had no network after the installation from the disc, and nothing of the studio opens without one. Ubuntu's disc holds two kernels, and ours had the older one, which does not know them. Now it has the newer one. There was no such card to try; the names stand in the drivers of the two kernels.
- Ubuntu installs security updates by itself, soon after the computer was switched on, and starts every service anew that uses a library from them. The studio was one of those, also in the middle of a recording.
- On an iPad that cannot get a newer Safari than 15, nothing of a song was drawn, the page did not hear the studio, so that its clock, its meters and its keys stood still, and a number stood behind its unit in Hebrew and Arabic. Before Safari 16.2 most lines and buttons had no colour. In Chrome 109, in Hebrew and Arabic, the line that moves stood 15 points beside its place. All of it works in both old engines now.
- In Safari before 17.4 and Chrome before 123, as on an iPad that stays at iPadOS 16, the faders of the mixer lay down and were as short as a fingertip. The test of the pages now touches one.
- Whoever set the studio up from a phone had a code to scan on the same screen. Now a touch opens the app for the codes there.
- After the sound card had lost something while recording, what was played on the keys lay in its place, but its notes were written down too early by as much. A recording also went on after the stop for as long as all that the card had lost in it, up to two seconds.
- In Hebrew and Arabic the program's name stood behind its version, a file with a Hebrew name behind its ending, and a prefix could be on another line than the English word it belongs to.
- Under the clock the word for a bar stood behind its number in Hebrew and Arabic, and a take of a track with a Hebrew name was "1 Take" in English. The test of the pages now looks at every number behind a word.
- The question about a file of the library and the list of what was done still showed a Hebrew file name behind its ending. The test of the pages saw it only when that file happened to be the newest, once on a Mac of GitHub. Now it always is.
- On Windows a copy of a project on another computer was compared with what Windows still had in its own memory, and not with what had arrived there.
- On Windows a file that somebody else has open cannot take the place of another one, and a virus scanner opens whatever is new. A song that was saved at that moment would have been reported as a fault of the disk. A trial in Wine, which is stricter there than Windows, showed it. Now the studio tries again for two seconds.
- On Windows, after the program was removed, its empty folder stayed as long as a browser was open that the studio had opened.
- The titles of the installer for Windows were in Hebrew letters that Windows had taken from another font, and in Arabic a line of the removal was cut. The pictures of a real Windows showed it.
- With the live studio 0.15.2 on the disc, a new computer without the internet could not be installed. The studio asks for a newer part of SSH than Ubuntu's disc has, and Ubuntu took the rest of SSH away for it. Now the disc brings all of it. GitHub's empty computer showed it before a disc went out.

## What only a real device can tell

In this order, because each depends on the one before:

1. **The sound card on the studio's computer.** Record 30 minutes with all inputs. Look for "skipped" in the notes. Measure the latency with a cable.
2. **A singer** with headphones: is the delay comfortable, and does the voice sit on the beat?
3. **The Pa4X.** Save everything to a SET first. Then: does the studio find its model over USB? Does Import SMF take a rhythm, with SHIFT and Execute? Does a style that leaves by Export SMF open here in its parts, and does it come back without Initialize with its settings as they were? Does a new set with one user bank load, and is everything else still there?
4. **A Mac mini M4**: opening the application, which macOS stops at first because nobody has signed it, the same as 1, and the plug-ins that are installed there. The question about the microphone was answered by the test on a Mac with macOS 15, and the card opened at once. On macOS 26 it never came onto the screen of GitHub's Macs.
5. **A computer with Windows**: opening the installation file, which Windows stops at first because nobody has signed it, the question of its firewall when tablets are let in, and the same as 1.
6. **The QNAP**: turning on the copies in the settings, and bringing one project back from there.
7. **A tablet** as a second screen, with fingers.

Until then the studio itself says "not tested" for every KORG model.

# KORG models

**No model has been tested on a real instrument yet.** The studio shows every one as "not tested", and a model only changes that after a licensed test file was loaded and played on the instrument itself. Everything below comes from KORG's manuals.

| Model | Data | Folders of a SET, from its manual | Import SMF, from its manual |
| --- | --- | --- | --- |
| Pa4X, Pa4X Oriental, Pa4X Musikant | SET | yes | yes |
| Pa800 | SET | yes | yes |
| Pa600 | SET | yes | yes |
| Pa1000 | SET | yes | not checked |
| Pa700, Pa700 Oriental | SET | yes | not checked |
| Pa300 | SET | yes | not checked |
| Pa3X Le | SET | yes | not checked |
| Pa3X, Pa900, Pa600QT, Pa588, Pa500, Pa2X Pro, HAVIAN 30 | SET | not checked | not checked |
| Pa1X, Pa1X Pro, Pa1X Elite, Pa80, Pa60, Pa50, Pa50SD, microARRANGER, Liverpool | SET | not checked | not checked |
| Pa5X | KST | the studio keeps it, and does not build one | not checked |

"Not checked" means that the manual was not at hand, not that it does not work. The studio says so when such a model is chosen.

International, Oriental and other regional versions, and the version of the operating system, can hold different factory sounds. A style that uses a sound the instrument does not have plays another one. The studio cannot see that from the files.

## What the studio does with these rules

| The manual says | The studio |
| --- | --- |
| Loading a set overwrites only the banks that it holds | builds sets with the chosen banks alone, and shows them before |
| Loading a set with a PCM folder deletes every user sample in memory (Pa4X) | warns when a set holds samples |
| Factory banks are only written when their protection is turned off | never copies them into a new set |
| Older data on a Pa4X: Global is not loaded, Favorite banks above 10 and Performance banks above 11 are not loaded, Performances become Keyboard Sets | says which files will not arrive |
| Sets of the oldest models: the SET first, then the PCG files from PROGRAM | says so |
| Pa1000: no Favorite banks, banks above 9 are not loaded, no presets of voice, scale and MIDI from other models | says so, and names the User banks instead |
| Pa5X: KORG's own tool turns a SET into a KST | says so and builds nothing |
| An operating system is for one model only | links to KORG's page, and never loads or sends one |
| Sticks are FAT16 or FAT32 | warns about a file above 4 GB |

## On its cable

Over USB a Pa may show a computer two names, and its manuals say what each is for: KEYBOARD is what the instrument sends, its keys and its controllers, and SOUND is where its sounds are played from outside ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=896), [Pa600](https://www.manualslib.com/manual/688476/Korg-Pa600.html?page=319), [Pa3X Le](https://www.manualslib.com/manual/855081/Korg-Pa3xle.html?page=450)). The studio says so, and when it finds a Pa it offers to connect both directions with one button. On Linux one name can be both.

It follows the clock of the studio when its Clock Source, under Global, MIDI, General Controls, is USB or MIDI. In Song Play it always goes by its own ([Pa600](https://www.manualslib.com/manual/688476/Korg-Pa600.html?page=154), [Pa300](https://www.manualslib.com/manual/828914/Korg-Pa300.html?page=162), [Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=902)).

## Sounds of one's own

An instrument, a drum kit or a sound of the library becomes a file that a KORG loads. All of these models take single sounds as WAV, KSF and AIFF, with 8 or 16 bits and from 11,025 to 48,000 frames in a second. The studio writes 16 bits, raises a lower rate, and cuts a longer sound with a short fade.

| Model | One sound, in frames | Whole instrument (KMP) | SoundFont (SF2) | Where it says so |
| --- | --- | --- | --- | --- |
| Pa5X | not said | yes, one side in each file | yes, in stereo as well, since OS 1.3.1 | [New Features 1.3.1](https://cdn.korg.com/us/support/download/files/7591b72a556c8572139abfa7930be515.pdf), [specifications](https://www.korg.com/us/products/synthesizers/pa5x/specifications.php) |
| Pa4X, Oriental, Musikant | 1,048,576 | yes | yes | [manual, page 472](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=472) and the next ones, [page 495](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=495) for the names of two sides |
| Pa3X Le | not said | yes | yes | [manual, page 252](https://www.manualslib.com/manual/855081/Korg-Pa3xle.html?page=252) |
| Pa2X Pro | 1,048,576 | yes | not named | [Advanced Edit](https://cdn.korg.com/us/support/download/files/74f4a94b3c0cbe12e4965e983393d74b.pdf) |
| Pa1X | 524,288 | yes | not named | [manual, page 229](https://www.manualslib.com/manual/1146916/Korg-Pa1x.html?page=229) |
| Pa1000 | 1,048,576 | yes | yes | [manual, page 468](https://www.manualslib.com/manual/1300117/Korg-Pa1000.html?page=468) |
| Pa900 | 1,048,576 | yes | yes | [manual, page 246](https://www.manualslib.com/manual/837545/Korg-Pa-900.html?page=246) |
| Pa800 | 1,048,576 | yes | not named | [Advanced Edit](https://cdn.korg.com/us/support/download/files/4ec419fed5c2247621b42ec46ddfc18d.pdf) |
| Pa700, Oriental | not said | yes | yes | [specifications](https://www.korg.com/us/products/synthesizers/pa700/specifications.php): "Loads KORG, WAV, AIFF and SoundFont formats" |
| Pa80 | 288,000 | no | no | [manual, page 146](https://www.manualslib.com/manual/831702/Korg-Pa-80.html?page=146) |
| All others | not checked | not checked | not checked | |

- No model imports a whole drum kit. For a kit the studio offers its sounds as WAV files first, with a list of their keys, and as a whole instrument second. That one plays on the keys as an ordinary sound.
- A KMP lies beside a folder of its name with a KSF for every sound, which is how a Pa4X exports one. In stereo there are two of each. Their names end in "-L" and "-R", and for a Pa5X in "_L" and "_R".
- A KMP says which keys a sound has, how high it is, and where it goes round. The level of a sound is in its samples. Its place between left and right is written, but KORG's description of the format calls that value unused, so it may be lost in mono. The attack and the release of the instrument are only in the SoundFont.
- The layout of KMP and KSF is in the parameter manuals of the [Triton Studio](https://www.manualsdir.com/manuals/162161/korg-triton-studio.html?page=295), the [Triton Le](https://www.manualsdir.com/manuals/159492/korg-triton-le-electric-keyboard.html?page=257) and the [NAUTILUS](https://www.manualslib.com/manual/1942309/Korg-Nautilus-Series.html?page=949).

What was checked without an instrument is in [qa.md](qa.md).

## Official sources

What the studio says about each on the page "KORG", tab "Links", where they can be filtered by model. Looked up on 24 December 2026. Nothing from there comes with the studio.

| Source | What it has | Licence | Fits |
| --- | --- | --- | --- |
| [Bonusware](https://www.korg.com/us/features/arrangers/bonusware/) | Styles, sounds, performances | Most are free and may be passed on unaltered, not for money. Shareware is free to try | A list for every model. Some files say which system they need, and some Arabic styles need the card RMC-PCM02 |
| [KORG Shop](https://shop.korg.com/PA) | Packs of styles and sounds | Most are paid. The terms come with the pack | Written beside every pack |
| [Downloads](https://www.korg.com/us/support/download/) | Manuals, system updates | On the page of each file | One model each |
| [Downloads for the Pa5X](https://www.korg.com/us/support/download/product/0/895/) | The system, 1.5.1 of 21 December 2026, and manuals | For whoever bought the instrument. One backup copy | Pa5X only |
| [Pa4X Oriental](https://www.korg.com/us/products/synthesizers/pa4x_oriental/) | What the instrument has | A page to read | Its sounds, styles and pads are not in an ordinary Pa4X |
| [KORG PA Manager](https://www.korgpamanager.com/features/) | Another company's program that edits SET files | Sold on its own site. The studio is not connected to it | By its own site, Pa80 to Pa5X |

## Before anything is loaded

1. On the KORG, save everything to a new SET on a USB stick.
2. Bring this SET into the studio as a backup. It is kept with a checksum for each file.
3. Build the new set, look at the preview, and copy it to the stick.
4. Load it on the KORG's own screen, bank by bank.
5. To go back, load the SET of step 1.

## Manuals

From manualslib.com: 1354785 (Pa4X), 820702 and 523477 (Pa800), 688476 (Pa600), 828914 (Pa300), 855081 (Pa3X Le), 1300117 (Pa1000), 837545 (Pa900), 1146916 (Pa1X), 831702 (Pa80). The update guide of the Pa4X to version 2, from KORG.

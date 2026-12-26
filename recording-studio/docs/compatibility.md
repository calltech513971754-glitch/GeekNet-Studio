# KORG models

**No model has been tested on a real instrument yet.** The studio shows every one as "not tested", and a model only changes that after a licensed test file was loaded and played on the instrument itself. Everything below comes from KORG's manuals and site.

| Model | Data | Folders of a SET, from its manual | A rhythm as a MIDI file |
| --- | --- | --- | --- |
| Pa4X, Pa4X Oriental, Pa4X Musikant | SET | yes | whole |
| Pa1000, Pa800, Pa700, Pa700 Oriental, Pa600, Pa300, Pa3X Le | SET | yes | whole |
| Pa3X, Pa2X Pro, Pa900 | SET | not checked | whole |
| Pa1X, Pa1X Pro, Pa588, Pa500 | SET | not checked | part by part |
| Pa80, Pa60, Pa50, Pa50SD, microARRANGER | SET | not checked | with a program by KORG |
| Pa600QT, HAVIAN 30, Pa1X Elite, Liverpool | SET | not checked | not checked |
| Pa5X | KST | the studio keeps it, and does not build one | part by part |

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

## Rhythms

A rhythm of the studio leaves as a MIDI file for "Import SMF". The studio asks for the model, and gives the file and the steps that its manual describes.

| The instrument takes | Models, and where it says so |
| --- | --- |
| A whole style from one file, by markers such as `v1cv1`. SHIFT is held while Execute is touched: without it the file goes into a single part | [Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=312), [Pa3X](https://www.manualsdir.com/manuals/162140/korg-professional-engineer-pa3.html?page=31), [Pa3X Le](https://www.manualslib.com/manual/855081/Korg-Pa3xle.html?page=166), [Pa1000](https://www.easymanua.ls/korg/pa1000/manual?p=308), [Pa900](https://libble.eu/korg-pa900/online-manual-825749/?page=0162), [Pa700](https://www.usermanuals.au/korg/pa700-rd/manual?p=312), [Pa600](https://www.manualslib.com/manual/688476/Korg-Pa600.html?page=68), [Pa300](https://www.manualsdir.com/manuals/857881/korg-pa300-arranger.html?page=226), and [Pa2X Pro and Pa800 with system 2.0 or later](https://www.korg.com/download/global/paseries/tutorials/ImportExportSMF.pdf) |
| One part at a time, into the place that is chosen in "To E/CV" | [Pa1X and Pa1X Pro](https://www.manualslib.com/manual/1146916/Korg-Pa1x.html?page=126), [Pa588](https://www.manualslib.com/manual/523464/Korg-Pa588.html?page=131), [Pa500](https://www.manualslib.com/manual/523479/Korg-Pa-500.html?page=131) |
| One part at a time, as a "Generic MIDI file", with system 1.5.0 or later | [Pa5X](https://www.korg.com/us/products/synthesizers/pa5x/newos_5.php). The same page says that it takes a whole style by markers too, but not how they are named, so the studio does not offer that |
| What KORG's "Style To Midi" makes of the parts, on a computer with Windows | [Pa80, Pa60, Pa50, Pa50SD, microARRANGER](https://www.korg.com/us/support/download/software/1/191/2455/). The manual of the [Pa50](https://www.manualslib.com/manual/828924/Korg-Pa50.html?page=55) sends its owners there |

All of them read format 0 with the same channels: bass on 9, drums on 10, percussion on 11, accompaniment on 12 to 16. A part in which nothing plays is left out of the ZIP. Names of files are written in the letters that a KORG shows.

## Rhythms that a KORG has already

They leave it by "Export SMF", in the menu that has "Import SMF". With SHIFT held while Execute is touched, the whole style goes into one file, with a marker at every part ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=316)). Without SHIFT it is only the Chord Variation that is chosen ([Pa800](https://www.manualslib.com/manual/523477/Korg-Pa800.html?page=141)). The studio opens this file in its parts, a person changes their order, notes, strengths and sounds, and it goes back by the way of the table above. The studio adds no music of its own to it.

| The manuals say | The studio |
| --- | --- |
| A marker is the name of a part, in small letters: `i`, `v`, `f` or `e` with a number, and `cv` with a number. A Variation has six Chord Variations, everything else has two. The metre stands at every marker ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=313), [Pa600](https://www.manualslib.com/manual/688476/Korg-Pa600.html?page=69)) | offers these places, writes them this way, and does not let two parts have the same one |
| Where a part begins, the file names the sound of each track with CC 0, CC 32 and Program Change, and its level with CC 11 ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=313)) | shows the three numbers and the level, and writes a volume (CC 7) of another file as CC 11 |
| "Initialize" deletes settings of the style, such as Key/Chord and the sounds. It is for a new style. For a file that came from a style that is being changed it stays empty ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=312), [Pa600](https://www.manualslib.com/manual/688476/Korg-Pa600.html?page=68), [Pa800](https://www.manualslib.com/manual/523477/Korg-Pa800.html?page=140)) | asks where the rhythm goes, and has other steps for one that goes back |
| Of several Chord Variations of one part, only the first one is loaded with "Initialize" ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=311), [Pa600](https://www.manualslib.com/manual/688476/Korg-Pa600.html?page=68), [Pa800](https://www.manualslib.com/manual/523477/Korg-Pa800.html?page=139)) | says so where a model takes one part at a time |
| A note beyond the last bar makes the part one bar longer ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=310)) | ends every note a moment before the part ends |
| Changes of the tempo inside a part are read. The tempo of the style and the volumes of its tracks are set on the instrument ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=309)) | keeps the changes, as in an ending that slows down, and the last step says to set the tempo |
| Only some controllers are read ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=306), [Pa300](https://www.manualslib.com/manual/828914/Korg-Pa300.html?page=201)) | keeps what the file has, and says which of them a KORG passes over |
| A Chord Variation has at most 32 bars ([Pa3X Le](https://www.manualslib.com/manual/855081/Korg-Pa3xle.html?page=143)) | warns when a part is longer |

The manuals name nothing in this file for the chord that a part was written in (Key/Chord), for the table that chooses between Chord Variations, or for the way a track follows the chord. These settings stay in the instrument, and are changed there.

## On its cable

Over USB a Pa may show a computer two names, and its manuals say what each is for: KEYBOARD is what the instrument sends, its keys and its controllers, and SOUND is where its sounds are played from outside ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=896), [Pa600](https://www.manualslib.com/manual/688476/Korg-Pa600.html?page=319), [Pa3X Le](https://www.manualslib.com/manual/855081/Korg-Pa3xle.html?page=450)). The studio says so, and when it finds a Pa it offers to connect both directions with one button. On Linux one name can be both.

What it sends while somebody plays leaves on the channels that are set under Global, MIDI, MIDI OUT Channels, for the keys and also for the tracks of a style ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=911)). A track of the studio can keep all of it as notes while it records the sound. They leave as a standard MIDI file of format 0, which a Pa4X plays in Song Play and changes in its Sequencer ([Pa4X](https://www.manualslib.com/manual/1354785/Korg-Pa4x.html?page=891)). The quarter tones of the studio's own keys are not in such a file, because a note of MIDI is one of twelve: on the KORG its scale is set for them.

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

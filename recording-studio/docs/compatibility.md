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
| Sticks are FAT16 or FAT32 | warns about a file above 4 GB |

## Before anything is loaded

1. On the KORG, save everything to a new SET on a USB stick.
2. Bring this SET into the studio as a backup. It is kept with a checksum for each file.
3. Build the new set, look at the preview, and copy it to the stick.
4. Load it on the KORG's own screen, bank by bank.
5. To go back, load the SET of step 1.

## Manuals

From manualslib.com: 1354785 (Pa4X), 820702 and 523477 (Pa800), 688476 (Pa600), 828914 (Pa300), 855081 (Pa3X Le), 1300117 (Pa1000). The update guide of the Pa4X to version 2, from KORG.

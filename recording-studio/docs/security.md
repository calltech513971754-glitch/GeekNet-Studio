# Security

As of 26 December 2026, version 0.8.1. What was tried here was tried by programs and by the author, not by somebody independent.

## Who could want what

A studio's computer stands in a network with other people's computers and phones. It holds recordings that belong to clients. So the questions are: can somebody in the network listen, change or delete; can a web page that the engineer happens to open do it for them; can a file from outside do harm; and does anything leave the computer.

## Coming in

| | |
| --- | --- |
| First administrator | Needs a code that only the computer's own screen shows. On a Mac and on Windows that is the window of the application, which also gives it to the browser there, after a #, the part of an address that no browser sends |
| Password | At least 10 characters, kept with scrypt (N 32768, r 8, p 1) and a salt of its own |
| Second step | A code from an authenticator app, for everybody. A code works once. Eight recovery codes |
| The clock for these codes | Without the internet the studio's can be wrong. Where the app is set up, with its secret on the screen anyway, and after a recovery code, the browser is believed what time it is. The studio keeps the difference. A code then has to fit the studio's clock with or without that difference, half a minute to both sides, whatever a browser says |
| Guessing | Five wrong tries lock the name for a minute. The answer does not tell whether a name exists |
| Session | 256 random bits in a cookie that pages cannot read, for 12 hours, only in memory: restarting the studio signs everybody out. A session that began with encryption stays with it: its cookie has a name that browsers take only from an encrypted answer |
| Roles | Every request is checked by the server, not only hidden in the page |
| The microphone at the desk | Only an engineer opens it. It closes after 2.5 seconds unless the page says again that the button is held, and at once when the page or its connection goes away |
| What was done | The last 500 activities, for administrators. Passwords, codes and sound are never in it |

## From other pages and computers

| | |
| --- | --- |
| In the network | HTTPS with a certificate that the computer made itself, so the browser of a tablet or another computer warns the first time. Whoever comes from there without encryption is only told the encrypted address, before the studio looks at anything else. It can be closed to the network, on a Mac and on Windows also while it runs: whoever is connected from another computer is out at once |
| On the studio's own computer | Its browser comes without encryption, because nobody is on the way. Whether somebody is on this computer is taken from the connection, and not from what the request says |
| Pages of other sites | The Origin has to be the studio's own, also for the WebSocket. A page that a browser refuses the socket speaks with requests, and only the session that opened its line can send them. Only JSON and raw files are accepted, which a form cannot send |
| Names that lead here (DNS rebinding) | Only the computer's own addresses and names are answered |
| Scripts and frames | A content policy allows only what the studio itself sends. Nothing is loaded from elsewhere |
| Too much | Requests are at most 256 KB, the notes of a rhythm or of a recording 8 MB, files 4 GB and a whole project 256 GB, and 500 MB of the disk stay free. What was uploaded and not used is removed after two hours |

## Files from outside

- A path inside a set or a ZIP can only lead into the set. Links and encrypted entries are refused.
- A ZIP that says it is small and is not, or that grows too much, is refused; what it says about its size is not believed.
- Sound files are read by a library written in Rust. A damaged one is refused. So is a MIDI file that is damaged, or that has more than 200 parts or 200,000 events.
- KORG's files are kept and compared, never run or interpreted.
- The settings of a plug-in inside the file of a project come from whoever made that file. They are given to that plug-in alone, in a process apart from the engine, and only when somebody opens that song. They are at most 32 MB.
- The library takes only the kinds of files that it knows, and gives them back as downloads or as sound, never as a page.

## Plug-ins

A plug-in is a program that somebody else wrote, and it can do whatever the studio itself can. So:

- Only files that are installed on the computer, in the usual folders for plug-ins, are loaded. The service cannot write into these folders, and nothing that is sent to the studio gets there.
- None runs inside the engine or inside the process that knows passwords and projects. Each chain has a process of its own, started with nothing but its sound and its settings, and with the limits that systemd sets for the whole service: no rights, the system read-only, no home folders, and no memory that is both written and run. On a Mac and on Windows there are no such limits.
- It does run as the user of the studio. A plug-in that wants to do harm could read the recordings. **Install only plug-ins that you trust**, from the makers or from Ubuntu.
- On Windows the libraries that a plug-in needs are looked for beside it and in Windows itself, and not in the folder of the person where the studio works.
- What a plug-in says about itself, such as names, knobs and values, is cut to a sensible length and shown as text, never as a page.
- Only sound engineers and administrators add, remove and turn them.

The 180 effects that come with the installation are two packages of Ubuntu, LSP Plugins and Dragonfly Reverb, unchanged and checked by Ubuntu's signatures.

## The encrypted file of a project

It is a ZIP with AES-256 (the form of WinZip), so that 7-Zip opens it too and nobody depends on this program.

- **The password decides.** This form turns a password into a key with only 1000 rounds, so a short one can be guessed quickly. The page suggests 100 random bits, and fewer than 12 characters are refused. The studio does not keep the password: whoever loses it loses the file.
- In such a ZIP the names of the files are not encrypted. So the names of versions and exports, which hold the name of the song, are replaced by numbers. Still visible are how many files there are, and the size and a 32-bit checksum of each. The time at which it was made is not in it.
- After it is made it is opened again and every file is compared by its SHA-256.
- When a file comes in, only the files that a project has may be in it, each only in its own place. One wrong bit, a missing or an additional file, and nothing of it is taken. It becomes a new project and never replaces one that is there.

## Copies on another computer

They are off until an administrator turns them on. Then the same encrypted files go to one folder, such as a shared one on a QNAP.

- Ubuntu's `smbclient` takes them there, in a process of its own with no more rights than the studio. It refuses SMB 1, and answers that are not signed. What is sent is encrypted already. Whoever looks into the folder sees the names of the songs, the times and the sizes.
- **The password of the user there** lies in the studio's folder, where only the service can read it, because the studio has to sign in by itself. No page ever gets it back. It is only used for that computer and that user: when one of them changes, it has to be entered again. SMB does not send the password itself, but whoever answers at that address can try to guess it from what is sent. So the studio should have a user of its own there, with a long password and with rights to this folder only.
- **The password of the copies** lies there as well. Administrators can see it, and nobody else.
- The names of the computer, of the shared folder and of the user are checked before they get to `smbclient`, so that none of them can be a command.
- A copy counts after it was read back from there with the same SHA-256. Only then the oldest one of the same project goes. It is emptied first, because a QNAP can keep what is removed over the network for as long as half a year. No other file in the folder is ever touched. When recordings of a project are missing from the studio's disk, a new copy says so in its name, and the copies that still have them stay.
- On a Mac and on Windows no `smbclient` is used. The person who is signed in opens the shared folder with the system's own means, which also keeps the password, and the studio writes into it with that person's rights.
- Whoever controls the studio's computer can remove the copies too. Snapshots on the QNAP protect from that, and its recycle bin does not.

## On the computer

The service runs as a user of its own without any rights, with systemd's protections: the system is read-only for it, it sees no home folders, and of all devices it gets only sound and MIDI. It may put its two sound threads before other work. Its folder is readable by it alone. `systemd-analyze security` rates it 3.4 of 10, "OK"; what remains is mostly that it answers the network.

On a Mac and on Windows it is an application of the person who is signed in, with that person's rights and without these protections. On Windows it is installed for this person alone, asks for no administrator, adds no service and nothing that starts by itself, and its folder lies in the person's own, which nobody else can open but an administrator of that computer. Whether the network may reach it is asked by the firewall of Windows, and only an administrator can allow it. Removing it leaves the recordings where they are.

## What leaves the computer

Nothing, until an administrator turns on the copies: then the encrypted files of the projects go to the one computer that was chosen. The program contacts no other: no reports, no updates, no fonts, no statistics. Links to KORG open in the browser when somebody presses them. No recording is ever used for finding faults.

## The public repository

It holds no recordings, no sounds or styles of KORG, no names of clients and no keys. The licences of all libraries inside the program are in `web/licenses.txt`, and a test compares the list with what is built in. The disc and the files for a Mac, for Windows and for Ubuntu are built by GitHub from this repository. NSIS, the tool that makes the file for Windows, is taken from its makers, and used only when its SHA-256 is the known one. **Whoever controls the GitHub account controls what the next of them contains**, so two-step verification there matters most.

## What was tried

More than 80 tests run against the whole program, among them: every address without signing in, and with each role; sessions and codes that were guessed, reused or old; a page of another site, another host name and a form; paths with `..` in many spellings; ZIP files with links, wrong sizes and paths; bodies that are too large. All of them were refused, with an answer that does not tell more than it should.

## Known limits

- The recordings are not encrypted on the disk. Whoever takes the disk has them. The installation can encrypt the whole disk instead.
- The certificate is self-made. On a tablet or another computer the first warning of the browser has to be accepted once, and it should only be accepted in the studio's own network. Every two years there is a new one, and the warning comes once more, because Apple's devices want none that counts for more than 825 days.
- The copies on another computer hold the projects. The library, the instruments, the backups of a KORG, the settings and the users stay on this computer only.
- The application for the Mac is not signed with an Apple account, and the installation file for Windows not with a certificate. So both systems warn, and Windows with Smart App Control refuses it. The SHA-256 beside each file tells whether a download is the file that GitHub built, and not who built it.
- A plug-in runs with the studio's own rights, as said above.
- Nobody independent has examined the program.

# Security

As of 24 December 2026, version 0.1.0. What was tried here was tried by programs and by the author, not by somebody independent.

## Who could want what

A studio's computer stands in a network with other people's computers and phones. It holds recordings that belong to clients. So the questions are: can somebody in the network listen, change or delete; can a web page that the engineer happens to open do it for them; can a file from outside do harm; and does anything leave the computer.

## Coming in

| | |
| --- | --- |
| First administrator | Needs a code that only the computer's own screen shows |
| Password | At least 10 characters, kept with scrypt (N 32768, r 8, p 1) and a salt of its own |
| Second step | A code from an authenticator app, for everybody. A code works once. Eight recovery codes |
| Guessing | Five wrong tries lock the name for a minute. The answer does not tell whether a name exists |
| Session | 256 random bits in a cookie that pages cannot read, for 12 hours, only in memory: restarting the studio signs everybody out |
| Roles | Every request is checked by the server, not only hidden in the page |
| What was done | The last 500 activities, for administrators. Passwords, codes and sound are never in it |

## From other pages and computers

| | |
| --- | --- |
| In the network | HTTPS with a certificate that the computer made itself, so the browser warns the first time. It can be closed to the network |
| Pages of other sites | The Origin has to be the studio's own, also for the WebSocket. Only JSON and raw files are accepted, which a form cannot send |
| Names that lead here (DNS rebinding) | Only the computer's own addresses and names are answered |
| Scripts and frames | A content policy allows only what the studio itself sends. Nothing is loaded from elsewhere |
| Too much | Requests are at most 256 KB and files 4 GB, and 500 MB of the disk stay free |

## Files from outside

- A path inside a set or a ZIP can only lead into the set. Links and encrypted entries are refused.
- A ZIP that says it is small and is not, or that grows too much, is refused; what it says about its size is not believed.
- Sound files are read by a library written in Rust. A damaged one is refused.
- KORG's files are kept and compared, never run or interpreted.

## On the computer

The service runs as a user of its own without any rights, with systemd's protections: the system is read-only for it, it sees no home folders, and of all devices it gets only sound and MIDI. It may put its two sound threads before other work. Its folder is readable by it alone. `systemd-analyze security` rates it 3.4 of 10, "OK"; what remains is mostly that it answers the network.

## What leaves the computer

Nothing. The program contacts no other computer: no reports, no updates, no fonts, no statistics. Links to KORG open in the browser when somebody presses them. No recording is ever used for finding faults.

## The public repository

It holds no recordings, no sounds or styles of KORG, no names of clients and no keys. The disc is built by GitHub from this repository. **Whoever controls the GitHub account controls what the next disc contains**, so two-step verification there matters most.

## What was tried

31 tests run against the whole program, among them: every address without signing in, and with each role; sessions and codes that were guessed, reused or old; a page of another site, another host name and a form; paths with `..` in many spellings; ZIP files with links, wrong sizes and paths; bodies that are too large. All of them were refused, with an answer that does not tell more than it should.

## Known limits

- The recordings are not encrypted on the disk. Whoever takes the disk has them. The installation can encrypt the whole disk instead.
- The certificate is self-made. The first warning of the browser has to be accepted once, and it should only be accepted in the studio's own network.
- There is no backup yet other than copying the folder.
- The application for the Mac is not signed with an Apple account.
- Nobody independent has examined the program.

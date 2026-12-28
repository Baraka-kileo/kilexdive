# 18 use cases from "People Are Using GPT Skydive for Wild Things Now"

Judged from our design, not yet tried in the app. Each group needs one general ability, not a rule per example.

| # | Use case | Ours |
|---|---|---|
| 18 | Read a profile, write replies in a chat app | likely |
| 17 | Teach painting from a camera picture, pause a video when the user falls behind | partly: needs watching |
| 16 | Switch cameras when the head turns, act on a finger snap | no: needs watching and sound |
| 15 | Play Clash Royale and Minecraft by voice | slow turn games only |
| 14 | Fact-check a live debate, moustache on a face | no: needs watching, hearing the PC, following |
| 13 | Live translation written under each speaker | no: needs hearing the PC |
| 12 | Control the PC from a phone | no: needs a phone page |
| 11 | Sort an inbox of AI agents, answer their questions | likely |
| 10 | Make a beat in FL Studio from a spoken description | partly: controls are only pixels |
| 9 | Typing test at top speed | likely |
| 8 | Explain a football game while it plays | no: needs watching |
| 7 | Find one clip among hundreds, edit in Premiere | partly: needs looking through many files |
| 6 | Copy the style of a reel in CapCut, post it on three sites | partly; posting always after a yes |
| 5 | Play a video or edit by voice only | likely |
| 4 | Explore and test an app, write down how it works, hand it to a coding AI | partly: loses track on long jobs |
| 3 | Move a robot arm from a camera picture | no: needs fast small moves |
| 2 | Point and talk in a 3D home | no: needs special hardware or app |
| 1 | 25-second quiz: look up in another tab, answer | risky: 2-3 s per thought |

## General abilities to build
1. Keep watching a place and act on change (17, 16, 14, 8, 11).
2. Hear the PC's own sound, separately from the user (14, 13, 8, 16).
3. Follow and draw on moving things (17, 14, 13).
4. Fast loop: small local steps between two AI answers (15, 3, 1).
5. Explore and test: a written checklist of screens, what was tried, what happened, kept over a long job (4, 7).
6. Look through many files or pictures at once (7, 6).
7. Phone page to talk to the PC (12).

## How each ability can be built (design, nothing here is tried yet)
- **Watch:** the AI names once what to wait for. The app compares that small area itself and calls the AI only when it changes.
- **PC sound:** Windows can hand over its own sound apart from the microphone. Never treat it as the user's command. Check the load of two speech streams on this laptop.
- **Fast steps:** the AI gives a small rule set ("if this appears, do that", "hold until"), the app runs it without asking again. "Stop" always works.
- **Make the file, not the clicks:** a beat as a MIDI file, a cut as a timeline file the editor can import. Then open it in the app. Also avoids tiny pixel controls.
- **Many files:** put small pictures of many clips on one numbered sheet, so one look covers dozens.
- **Explore and test:** the app, not the AI, keeps the list of screens, tried buttons, results and what is left. Never presses send, buy or delete while exploring.
- **Phone:** a page on the home network, paired by a code shown on the PC.
- **Quiz speed:** open the lookup tab early and get the next answer ready while the page changes.
- **Not possible or not useful:** 3D home without the headset, reflex games, seeing protected films (black picture).

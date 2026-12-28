# What to take from Freefall and similar apps (28 Dec 2026)

Read from their code and about 200 reports of real users. Nothing here is built. Freefall, OpenSky, ZeroDrag and the Windows forks are MIT, openSkydive is Apache-2.0 (keep its notice).

## Build 1: fast and honest
1. Start safe typing, scrolling and keys while the answer still streams. Now only open/switch/list and clicks on links, tabs and items start early, and the first other step closes the stream (`harness.rs` stream_act_rx, `ahead.rs` may_start_early).
2. Wait less after opening a page. In one log opening took about 2.3 s. Measure first.
3. After typing, compare the field before and after (`verify.rs` verify_field_value is never called). After scrolling, check that the page moved. Never say done otherwise. Skip passwords.
4. Commands without AI: "again", "a little more", "another page", any key chord, click at the pointer. Back/reload/new tab only in a browser.
5. Yes-check on the real button found, in more languages (Submit, Pay now, Checkout, Tuma, Lipa, Futa), also for click_number, clicks by position and MCP clicks by id. Not more questions for harmless things.
6. A speed test that fails when a change makes the app slower.

## Build 2: fewer AI turns
7. Skip a screen picture that did not change. Ignore the blinking caret.
8. Check "finished?" on the PC first, from the controls. Ask a small model only when unclear.
9. Try Haiku 5.5 for single clear steps. Compare mistakes, not only time.
10. Windows' own text recognition for pages without controls.

## Later
Learn a job once, watch a place, reading in a helper process that can be restarted, pause when the user takes the mouse, keys in the Windows vault, work without the user's mouse, phone.

## Do not copy
Waiting for key release, a paid question before most clicks, background clicks that report success unchecked, constant "you took control" pauses.

## Decided after the debate (28 Dec 2026)
Two helpers argued for speed and for reliability, answered each other once, and agreed on this:
- Early start: only scrolling, and typing into one certain box after the user has finished speaking, without Enter or clearing. No buttons, Enter or shortcuts.
- After opening, wait for the next named control instead of a fixed time, and only once the address or app in front is really the new one.
- The PC checks typed text by reading the box before and after. It never types again by itself. An app that does not tell counts as unknown.
- The extra look before "done" is dropped only for one-part jobs in which the PC saw every step work.
- A picture is skipped only when it is exactly the same as the last one sent. Small gain, so last.
- Not built: automatic retyping, "almost the same" pictures, a second AI that checks the first.

Next to measure: the AI's hidden thinking time, and sending the screen before the words.

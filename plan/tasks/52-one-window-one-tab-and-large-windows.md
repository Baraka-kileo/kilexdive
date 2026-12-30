# 52. One window, one tab, and large windows

The user saw apps opened twice, a new tab for every page, and small windows that were hard to click in.

All in plain code, no extra AI call. The prompt got shorter.

- A running app is brought to the front, known by its program (also through its Start menu shortcut), not by a word in a title. One more only when the user's words ask for it.
- An open folder or file is shown, not opened again, when that is certain.
- A page that is already open is switched to. The next page of a job uses the tab the job opened, unless something was typed there, the user named that site, or several pages are wanted.
- A window that is opened or worked in is made large, once per job. Setting `maximize_windows` ("Large windows").

## Done when
- [x] The decisions have tests (`opening.rs`, shortcut reading in `apps.rs`).
- [ ] The user tried it on their own PC.

## Learned
- Background tabs do not tell their address, so only tabs the app opened itself can be found again.

# 71. What the user found in versions 36 and 37

Size: M. After 70.

- Memory is the first part of Settings, called "Personalization". Nothing else about it changed: the pop-up stays.
- The living face of the bar is also on Home (`companion/pet.rs`): it looks at the mouse, listens, thinks, is happy or sorry, sleeps, and greets when it is pressed.
- The quick helper pressed "Reset" after "I can departure anytime". A remark presses nothing now, and a button that takes work away is pressed only when the user says so.
- Research is not used for what is on the screen or in the user's own apps. The first try is turned down by the app, for every AI.

Done when: tests pass, the pages look right, and the user tried it.

## Learned

- Tests that click `section-N` in Settings go by position. A new page at the top moves them all: search for `section-` too.
- Kept pictures of steps are 640 wide at quality 50. The user finds them too blurry.

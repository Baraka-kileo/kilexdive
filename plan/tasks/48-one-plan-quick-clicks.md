# 48. One plan, quick clicks

**Size:** medium. **Needs:** 47.

Long jobs stop before almost every click, because the main AI plans one press at a time. Now it plans the whole job once, and the app carries the plan out.

## Build
1. The instructions ask for every press until the job is done, also on pages not open yet, with the names the AI expects. It stops before a press that depends on something it must read first. Remove as many characters as are added.
2. A planned `click` whose name is on the screen is pressed without any AI, as before.
3. If the name is not there once the page rests, the quick brain (Google or Jev key only, the small Claude is too slow here) picks the control by meaning. Options: the controls, `done`, `other`. Sure from 0.7.
4. A press found by meaning keeps its step open. On the next page the same step is asked again first: another control is pressed, `done` from 0.5 closes the step, everything else goes to the main AI. The control just pressed counts as nothing left.
5. Never by meaning: sending, paying, deleting, signing in, password boxes, disabled controls, typing.
6. Stop, Esc and new words end it at once, as before.

## Learned
- Asking "does this press carry out the step itself?" is not safe: Google said yes to only opening the page and skipped the real press (4 of 20 jobs).
- Looking for the step again on the next page: 28 plans of 15 made-up jobs, 0 wrong or skipped presses, 100 of 119 presses without the main AI, 0.39 seconds in the middle.

## Done when
- Tests cover: name found, found by meaning, step kept open, unsure goes to the main AI, a risky name is never pressed.
- One real job of four or more presses was watched in the app.

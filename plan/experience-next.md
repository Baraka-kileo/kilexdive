# The whole experience: what we decided

Preview: `app-to-try/experience.html` (not in this repo). Nothing here is built yet.

## How much to show
| When | Show |
|---|---|
| Doing | Pointer and one steady line in the bar. At the end one result line, with Undo. |
| Answering | One solid bubble, 1 to 3 lines, beside the thing. |
| Teaching | One mark and one sentence, then wait for the person. |
| Job of 2 or more parts | Tiny dots in the notch. A click on the notch opens the list of parts, another closes it. It never opens by itself. |

## Where it speaks
- Questions come to the user's mouse. Answers about a thing sit beside that thing, on a free side.
- The bubble never chases the mouse and never takes Enter or other keys from the app in use.
- The bar has two sizes (resting, live), never measured from its words. No answers in the bar.

## When it asks
- Only before sending, posting, paying, deleting or signing in: one question, with the real name and address read from the screen by our code.
- Full control (a switch in Settings, off at first): sends and posts without asking. Paying and deleting for good still ask, and signing in stays with the person.
- Everything else: do it, say what was chosen, offer Undo. Remember the usual choice (which Ana).

## Build order
1. No AI call for half sentences. A finished first command still starts while the person talks. Taking the mouse pauses the job. Right window first. Steady bar. Pointer stays until the end.
2. One bubble and one pen style, letters always readable, voice starts with the first words.
3. Long jobs: saved facts, change one part, every part checked by code before it says done.
4. Teaching one step at a time; "tell me when", "this and this", "do the rest", "put this there".
5. Settings with live samples (pointer size, shape, click, colour, voice).

## Needs proof on real apps before promising
- Finding the thing under the mouse in every app.
- "Tell me when this is finished": some hidden or minimised windows cannot be read.
- Checking each part really happened (small models say done too early).
- Following a face in a moving video through cuts.

## Not doing
A timeline or cards that are always on the screen. Shake to clear (fires by accident), timed "Stuck?" offers, many notes at once, marks on losing choices, a mark on every click, letter-by-letter long answers, suggestions nobody asked for, recording the screen all day. Two jobs at once stays on hold.

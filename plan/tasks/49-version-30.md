# 49. Version 30: finish a long job without wasting time

Size: M. Built on version 28.

## What changes
1. Pasted or typed words count as finished when Enter is pressed. Before, every step waited for more words.
2. One short line about the PC at the start of a job: date, country, number and date style, main browser. The sign that formulas need only once Excel is in front.
3. `"learned"` in an answer is kept and repeated for the rest of the job (six at most, short).
4. The same text entered a third time brings a note to find the reason and go another way.
5. No box around empty space, a whole window or half of it. Marks go when the job acts somewhere else.
6. The voice no longer pauses for its own echo, and misheard echo is not taken for a request.
7. The notch floats as a pill on Windows. On a Mac it stays at the edge, where the real notch is.
8. A box gets a real click in its middle before text goes in, and the cursor is checked. Same for buttons of dialogs.
9. A control that is gone is looked up again in the window that is there now. "OK" and "Delete" of another window are not.
10. Another document of the same app is refused once if the user did not name it.
11. When an app does not answer, one wait is enough (it was three, together five seconds), and the AI is told.

## Done when
- [ ] All tests pass on GitHub.
- [ ] The Excel job in `practice` runs with fewer waits than the 34 of version 28.
- [ ] An answer is spoken to its end with loudspeakers on, and nothing is answered twice.

## Learned
- Word: text went into "Replace with" while the cursor stayed in "Find what", so styles went to the wrong box.
- Speech for others near the microphone can still get into a running job.
- Answers are spoken for two sentences or 220 letters at most, on purpose.

# 64: Everything from BUA Dive version 6, joined into ours

Size: L (one join, it cannot be split)
Start from: upstream `e3a4ae0` (6.0.1 and the fixes after it) and our version 34.

- Theirs: one talk per job, memory after a restart, checks while working, voice engine, languages, hold to talk, wake words, key safety, models.
- Ours: the bar, notes, answer cards, drawing, lessons, shortcuts, research, undo, questions before a risky step.
- An answer stays until a new one is ready or the user closes it. Keep and Pin are always seen. A click outside closes the notes.
- The app never installs upstream's releases over ours.

Done when: every job of "Build a version to try" passes, and the user has tried version 35.

## Learned
- Upstream moved many files into folders, so our changes to old files had to be carried over by hand.

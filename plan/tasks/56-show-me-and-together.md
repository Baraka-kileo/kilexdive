# 56. Show me, teach me, and leave at the right moment

The user wants it to feel like Jarvis: quiet during normal work, and the right picture when somebody asks to be shown something. It improves what exists: the same card, the same marks, the same lessons.

- **Pictures in the answer card** (`caption/picture.rs`): line graph, bars, shares, table, process, idea map, sketch, sum. The AI sends a few lines between `~~~bars` and `~~~`; the app draws. What cannot be drawn stays words.
- **Tokens**: how to ask for a picture or a lesson is sent only when the request asks for one, once in a conversation. Normal jobs cost nothing more.
- **Leaving**: shorter times. It goes when the user works on (keys, wheel, click, another window) after a third of its time, and when the app acts for another request that has nothing to do with it. After a long job it waits for the first move of the mouse. It flies into the notch. "Show that again" brings it back without AI.
- **Teaching**: a green tick on each step that was done, help offered once to whoever is stuck, and a spoken reason for each step.

**Done when** the tests pass, the pictures `note-*.png` and `lesson-tick.png` look right, and the user tried it.

Left out: the words that call for a picture are known in English, Swahili and Indonesian. In other languages the AI answers in words and simple tables. The Mac does not notice keys and the wheel.

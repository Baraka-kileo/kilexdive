# 57. Talk in the room, and "do that for me"

Somebody talking nearby used to stop a job or end a lesson. And "click it for me" was forgotten as soon as the next request began.

- **The ear** (`buadive-providers/src/quick.rs`): while a job or lesson goes on, words that may not be for the app are checked by a small AI beside the work. The work does not wait. Only words meant for the app come through. "Stop", "no, ...", "continue", answers to a question and typed words are never held up.
- **What was shown** (`about.rs`): the names of the things pointed at last, and the lesson steps left, are kept for three minutes. "Do that for me" presses a single harmless thing at once, without AI. Anything else goes to the AI with one line that says what "that" is.
- **Lessons**: a question is answered and the lesson goes on from the same step. After the last step the new screen goes along, so the AI need not look first.

**Done when** the tests pass, `tests/live_lesson.rs` passes in a real browser with real clicks, and the user tried it.

Left out: Codex and other command line AIs without a quick side question. There a lesson ignores remarks and a job takes the words in. Talk nearby that sounds like a request to a computer can still fool it.

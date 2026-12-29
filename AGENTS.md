# For any AI working on this project

This is a fork of BUADive (Rust, Windows first). We are turning it into a desktop helper that listens, acts, and answers **on the screen**. The user is not a programmer: write to them in short, plain words.

## How to work
1. Read this file and **one** task from `plan/tasks/`. Do not read the whole project.
2. Do only that task. If it turns out bigger than its size says, stop and split it into new task files.
3. Every task ends with tests. Never tick a task whose "Done when" was not checked for real.
4. Tick it in `plan/README.md`, commit as `task NN: what changed`, and push to the `experience` branch.
5. Found something surprising? Add one line under "Learned" in the task file.

## Rules that never change
- **The AI decides what, the app decides how.** The AI sends an item and a few words. Our code finds the space, draws, animates, moves and follows. Never ask the AI for screen positions if an item id exists.
- **The user's exact words are never thrown away or summarised** while a job is open.
- **Every fix is general.** It works for every AI the app offers, and for every app and site. If it cannot, say which ones are left out in the same message, before anyone has to ask.
- **Say what you will build before you build it.**
- **Answer on the thing itself**, next to it, or in the notch, in that order.
- Never cover text, buttons or the user's pointer. The user's own mouse and keyboard always win.
- Always ask before sending, posting, paying, deleting or signing in. Never type a password.
- "Stop" and Esc work at every moment.
- Every new line in the AI's instructions costs tokens on every job. Remove one when you add one.
- It must work with a small, cheap model. If only a strong model can do it, move the hard part into our code.
- Do not log or commit what the user said or had on screen.
- Do not run the "Publish BUA Dive for Windows" workflow. It makes a public release.

## Where things are
| Part | File |
|---|---|
| Main loop, builds each AI request | `crates/buadive-agent/src/harness.rs` |
| Does the new speech change the job? | `crates/buadive-agent/src/agenda.rs` |
| What the job is, what was said and done | `crates/buadive-agent/src/task_record.rs` |
| Runs each tool | `crates/buadive-agent/src/executor.rs` |
| Instructions for the AI | `crates/buadive-agent/src/prompt.rs` |
| Commands without AI | `crates/buadive-agent/src/local.rs` |
| Boxes, arrows, labels | `crates/buadive-cursor/src/annotate.rs` |
| Answers as text on the screen | `crates/buadive-cursor/src/caption.rs` |
| Finds empty space | `crates/buadive-cursor/src/placement.rs` |
| Pointer drawing | `crates/buadive-cursor/src/overlay.rs` |
| Notch | `crates/buadive-app/src/notch.rs` |
| Settings | `crates/buadive-core/src/config.rs` |

The look and movement to copy is `plan/reference/feel-preview.html`. Open it in a browser.

Test one part: `cargo test --locked -p buadive-cursor`. Everything: `cargo test --locked --workspace`.

# Desktop agent: what to build and why

Written 28 December 2026.

## Why BUADive loses track

Measured from its own log of one session on this PC (about 20 minutes, Claude Opus 5.5, medium).

| Finding | Number |
|---|---|
| Times speech was turned into a "new task" | 27 |
| Of those, clearly the same request (judged by hand) | 21 |
| Usual wait for the AI, per step | 4.3 s |
| Total time waiting for the AI | 381 s |
| Total time doing actions, including deliberate waiting | 97 s |

1. **Pauses split sentences.** After 0.78 s of silence a sentence counts as finished. Any next sentence that does not start with a word like "and", "then" or "make it" interrupts the current job (`agenda.rs`, end of `route`).
2. **Mishearing.** "うん。" and Spanish text appear in the log; 8 of 73 logged requests contain Japanese or Chinese characters.
3. **Lossy memory.** Every 10 AI turns it starts a fresh AI session from a summary of at most 120 words. Without a summary, only the last 6 requests are passed on.
4. **"Actually" wipes the request.** A sentence starting with "actually" or "instead" replaces everything said before (`apply_cumulative_voice_update` in `harness.rs`). When a sentence is recognised as the same job, the words are joined correctly.
5. **Stored but not sent.** The job record keeps every sentence and result, but the block sent to the AI leaves both out (`to_prompt_block` in `task_record.rs`).
6. **Silent.** Voice replies are set to silent, and no sound playback was found in the code read.

## What Skydive does, and where it is weak

From OpenAI's page and Nate Herk's 22-minute test.

- Sees live video and hears speech directly, and keeps acting while it listens.
- Wrote four numbered notes with arrows in about 3 seconds.
- Gives long work to separate Codex threads, checks on them, and carries on with something else.
- Weak: slowed down after 20 to 30 minutes until restarted; got confused when the speaker talked to viewers; slow at typing documents and sheets; heavy on usage limits.

### How it handled several jobs at once (seen on screen, 7:00 to 12:00)

- Each long job was its own Codex chat, run by a stronger model (GPT-6.3 Astra, High). Skydive only wrote the instructions and checked back.
- It turned loose speech into a clear written brief, and sent each later remark to the chat it belonged to.
- It gave the second job its own folder and told it not to touch the game files, so the two could not clash.
- Each chat keeps its own full history on screen. Skydive can reread it, so it does not have to remember everything itself.
- It left the painting to ask a question about the other job, then returned to the painting.
- Parts of the video carry 2x and 3x badges, so those parts are sped up and must not be used to judge speed.

### How it writes on the screen (measured at 10 pictures a second, 0:45 to 0:47)

- The pointer turns into a dot. The dot flies to an empty spot, writes the words, and an arrow shoots to the exact item. About half a second per note, one after another.
- Text sits beside the item, level with it, never on top of it. Long answers go in the empty side of the page, with a coloured heading.
- Where the page is busy it adds a solid box behind the text. Sometimes the box still covers the page (13:23 and 15:01).
- BUADive's code instead shows all labels at once, 38 px above each item, cut to one line, with no check for what they cover and no follow when the page scrolls.

### Our rules for notes (working in feel-preview.html)

1. Look for the nearest empty space, level with the item, and never cover anything marked as content.
2. One at a time, in reading order, numbered when order matters.
3. Point at the source: every summary point is tied to the sentence it came from.
4. Stay attached when the page scrolls.
5. Put the answer on the thing itself when possible: fixes on the words, translation on the line.
6. The notch is only for state, progress, questions and Stop. Answers belong on the page.

More things people will ask, not built yet: explain this error, what changed since yesterday, circle what I should look at, read this aloud and follow with the pointer, fill this form with me, check this before I send it, undo what you just did, remind me when this finishes.

## Design: two brains and fast hands

1. **Listener (fast).** Always hears you, joins pauses, answers at once, never plans long work alone.
2. **Job board (memory).** One written list: goal, your exact words, steps done, step now, what is waiting. Every AI call gets it in full. Never summarised away.
3. **Planner (strong).** Opus for hard steps, a quicker model for simple ones. Long work runs beside the conversation.
4. **Hands.** BUADive through its MCP server: Windows' own list of buttons first, screenshots only when needed.
5. **Shortcuts.** If a file, link or app command can do it, skip the mouse. Successful jobs are saved and replayed without AI.
6. **Face.** Living icon, cursor, notes and arrows from `feel-preview.html`, plus a spoken voice.

## What to take from others

| Project | Licence | Idea |
|---|---|---|
| icode-dive | Apache-2.0 | Live voice plus a separate worker; keeps a compact context; stops when you touch the mouse |
| ZeroDrag | MIT | Runs actions while the AI is still writing; local commands without AI |
| Mikuda | MIT | Watching the screen as video through Gemini Live |
| Wingmode | Apache-2.0 | Simple commands matched locally; password apps blacked out |
| BUADive | MIT in Cargo.toml, no licence file | Hands. This project is a GitHub fork of it; see task 43 before sharing an installer |

These are from their code and documents. None was installed or run.

## Speed

Same small five-step task, two tries each, on this PC through Claude Code:

| Model | AI time |
|---|---|
| Haiku 5.5, low | 1.4 s |
| Sonnet 5.6, low | 1.4 to 1.9 s |
| Opus 5.5, low | 2.2 to 2.5 s |
| Opus 5.5, medium | 2.1 to 2.2 s |

Being 10 times faster than Skydive at everything is not realistic: it runs on OpenAI's own servers with a live video feed. Being faster is realistic for local commands, saved jobs, and work done through files or links instead of clicks.

icode-dive's documents report that live voice models alone finish only 47 to 52% of web tasks and 11 to 23% of Mac tasks, against 78.4% for Skydive. That is why the planner is separate.

## Order of work

Replaced by [the task list](../README.md). First idea, kept for history:

1. Sentence joiner (`turn_joiner.py`, first version done) and job board.
2. Connect to BUADive's hands and run five real tasks.
3. Spoken replies, then the icon, cursor and notes.
4. Long jobs running beside the conversation.
5. Saved jobs, camera, recording.

## Not proven yet

- The joiner was written after reading the log it was tested on, and that log has few truly separate requests. It needs new speech.
- BUADive's MCP server has not been run with our own listener.
- Gemini Live needs a working key. Third-party pages report a free tier; Google's own limits were not confirmed.

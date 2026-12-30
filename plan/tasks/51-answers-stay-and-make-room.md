# 51. Answers stay long enough and make room

Size: medium.

## Why
An answer lasted 0.4 seconds when a stray word started a new request. Long answers went before they were read. A bubble or card could sit on a button the user needed.

## Where
`crates/buadive-app/src/notch/answers.rs`, `crates/buadive-cursor/src/{bubble.rs,caption.rs,placement.rs}`, the LENGTH line in `crates/buadive-agent/src/prompt.rs`

## What to do
- An answer stays until its reading time is over (about 150 words a minute), the next answer is there, Esc or Stop. Old buttons still go at a new request.
- While the voice reads it stays; after that at least 3 seconds. A resting pointer stops the clock.
- Search the whole screen for a blank place when no side is blank. No dot when it is far from its thing.
- Step aside once: on a press on the words, or after the pointer rests 1 second on an answer that had to cover something.
- All plain code: no AI call, no new field, no longer prompt.

## Done when
The tests pass, and the user has seen an answer stay after a new request and make room.

## Learned
- A large empty text field looks blank in a picture, so it can still be covered. The step aside is for that.

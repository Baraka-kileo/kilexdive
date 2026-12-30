# 53. The voice never stutters

Size: medium. Needs: [29](29-a-voice-with-feeling.md).

## Why
The user hears "ka, ka, ka", and answers that are cut halfway.

## Where
`crates/buadive-voice/src/speak.rs`, `speak/pace.rs`, `speak/line.rs`, `speak/maker.rs`, `speak/flow.rs`, `echo_gate.rs`, `capture.rs`

## What to do
Begin a sentence only when the rest of it will come in time. If the computer is too busy for the natural voice, the voice of Windows says that answer. The app's own voice does not make it wait.

## Done when
A simulated loudspeaker counts no gap within a sentence at any speed, and the first sound comes no later than before.

## Learned
- On the user's laptop the natural voice needs 0.3 s of work for a second of sound when idle, and 0.9 to 1.7 s when other programs keep the processor busy. Then no buffer helps for long.
- Every piece costs as much as 1.2 s of sound extra, so short pieces are not cheaper to make.
- More priority for the voice gave no clear gain and takes time from the listening, so it was left out.
- An answer that is withdrawn and written again used to begin again from its first word.

# 47. A quick brain for simple presses

Size: medium.

## Why
In a measured job each answer of the main AI took 2.4 to 7.9 seconds, and the press itself 0.1. Most short requests need one choice from a list, not a plan.

## Where
`crates/buadive-providers/src/quick.rs`, `crates/buadive-agent/src/quick.rs`, `crates/buadive-agent/src/harness.rs`, `crates/buadive-providers/src/claude_stream.rs`, `crates/buadive-app/src/companion.rs`

## What to do
- Ask a small decision model at the same time as the main AI: Google Decision 2 or Jev with the user's own key, else a small Claude for a Claude sign-in.
- Three questions: which control, is one press all of it, is it risky. If any answer is weak, the main AI decides as before.
- Send only the request and the names of the controls. Never pictures, never protected fields. Nothing goes to Google or Jev unless the user chose it.
- Keep a started conversation ready, so that the first answer of a job does not pay for the start.

## Done when
A short request that does not name the button exactly is pressed faster than in version 26, and risky or unclear ones still go through the main AI.

## Learned
- Starting Claude's program costs 1.3 seconds: the first answer took 2.5 to 2.9 seconds cold and 1.4 to 1.5 with a spare.
- With "Full control" on, the spare had other instructions than the job, so all of them were sent again.
- Google Decision 2, 40 made-up requests in English and Swahili: the right control in 24 of 24, 0.54 seconds in the middle, 1.03 at most. The first wording of "is one press enough" let 18 of 40 end right, the new one 36 of 40, both without a wrong press.
- The small Claude: 20 of 20 on the first half, 0.96 seconds. The main AI needs 1.4 for its press.

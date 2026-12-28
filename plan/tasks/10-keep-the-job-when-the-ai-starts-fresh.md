# 10. Keep the job when the AI starts fresh

Size: medium. Needs: [05](05-send-your-exact-words-with-every-step.md), [06](06-send-what-is-done-and-what-is-left.md).

## Why
after 10 AI turns (`MAX_ACP_TURNS_BEFORE_ROLLOVER`) a new session starts from a short summary.

## Where
`crates/buadive-agent/src/harness.rs`

## What to do
Always put the whole job record in the first request of the new session. Use the summary only for older, finished jobs.

## Done when
a test with 25 turns still has the first sentence and every condition in the last request.

## Learned

# 08. Wait when the sentence is clearly not finished

Size: small. Needs: [07](07-pauses-do-not-start-a-new-job.md).

## Why
"search for the" is acted on after 0.78 seconds of silence.

## Where
`crates/buadive-agent/src/agenda.rs` (`fn unfinished_request`)

## What to do
Add endings such as "to", "with", "and", "called", "I want", "can you". Hold for up to 2.5 seconds more, show "Go on…" in the notch, then act on what is there.

## Done when
tests cover ten unfinished and ten finished sentences.

## Learned

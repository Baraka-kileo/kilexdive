# 25. Click when it arrives, not before

Size: small. Needs: [03](03-measure-where-we-start.md).

## Why
today the click is sent while the drawn pointer is still travelling for up to 180 ms, so it looks wrong.

## Where
`crates/buadive-agent/src/executor.rs` (`let cue`), `crates/buadive-cursor/src/overlay.rs`

## What to do
Shorten the travel to 60 to 140 ms by distance and click at arrival. In fast batches keep the 55 ms limit that exists. Measure before and after with task 03.

## Done when
click and arrival are within 20 ms, and the eight test requests are not slower by more than 3%.

## Learned

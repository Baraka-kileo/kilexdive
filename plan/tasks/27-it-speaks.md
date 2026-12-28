# 27. It speaks

Size: medium. Needs: [03](03-measure-where-we-start.md).

## Why
the setting for spoken replies exists, but `begin_utterance` is never called and nothing plays sound.

## Where
`crates/buadive-voice/src/speech_out.rs`, `crates/buadive-voice/src/capture.rs`

## What to do
Connect it to the voices built into Windows: free, offline. Say only short things: a start word, questions and the answer. Never read out what is already visible.

## Done when
a question gets a spoken answer that starts within half a second of the text.

## Learned

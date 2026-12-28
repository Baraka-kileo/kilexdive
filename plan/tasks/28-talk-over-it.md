# 28. Talk over it

Size: small. Needs: [27](27-it-speaks.md).

## Why
it must stop talking the moment you speak, and never hear itself.

## Where
`crates/buadive-voice/src/speech_out.rs`

## What to do
Use the existing `cancel_on_barge_in` and `is_likely_self_echo`.

## Done when
with loud speakers, ten spoken replies cause no false request, and speaking stops it within 200 ms.

## Learned

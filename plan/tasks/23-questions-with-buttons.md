# 23. Questions with buttons

Size: small. Needs: [22](22-one-notch-that-grows-and-shrinks.md).

## Why
answering must take one click or one word.

## Where
`crates/buadive-app/src/notch.rs`, `crates/buadive-app/src/confirm.rs`

## What to do
Show the question with two or three buttons. Voice answers work too. Keep the safety window in `confirm.rs` for sending, paying and deleting; do not weaken it.

## Done when
a question can be answered by click, by voice and by keyboard, and no answer never counts as yes.

## Learned

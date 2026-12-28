# 16. The pointer writes

Size: small. Needs: [15](15-draw-notes-one-by-one-with-moving-arrows.md).

## Why
it shows the user where to look next.

## Where
`crates/buadive-cursor/src/overlay.rs`, `crates/buadive-cursor/src/annotate.rs`

## What to do
The pointer becomes a dot, flies to the note, follows the words, then moves out of the way. This is only our drawn pointer. Never move the user's real one for a note.

## Done when
the real mouse stays free while notes are written.

## Learned

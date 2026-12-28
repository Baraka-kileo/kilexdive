# 17. Notes stay with their item

Size: medium. Needs: [15](15-draw-notes-one-by-one-with-moving-arrows.md).

## Why
when the page scrolls, today's labels point at the wrong thing.

## Where
`crates/buadive-cursor/src/annotate.rs`, `crates/buadive-uia/src/engine.rs` (`fn verify_target`)

## What to do
While notes are visible, look up each item's position about ten times a second, only for those items. Move the note with it. Hide it when the item is off screen or gone, bring it back when it returns. Remove all when the window closes.

## Done when
scrolling a page keeps every note on its item, and processor use stays under 3%.

## Learned

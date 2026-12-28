# 13. Find the best spot beside an item

Size: medium. Needs: [12](12-switch-on-written-answers-for-windows.md).

## Why
`ScreenMap::best` finds one place for the whole screen. Notes need the closest place to their item.

## Where
`crates/buadive-cursor/src/placement.rs`

## What to do
Add `near(target, w, h, taken)`. Score by what it covers first, then distance, then being level with the item, then arrows that would cross text. Copy the scoring of `place` in the preview. `taken` holds the item, other notes, the notch and the user's pointer.

## Done when
tests cover a menu on the left, three cards in a row, a full page and an item in a corner. Under 5 ms for ten notes on a 4K screen.

## Learned

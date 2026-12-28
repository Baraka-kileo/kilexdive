# 15. Draw notes one by one with moving arrows

Size: medium. Needs: [13](13-find-the-best-spot-beside-an-item.md), [14](14-one-short-request-for-notes.md).

## Why
today all labels appear at once, cut to one line, 38 pixels above the item.

## Where
`crates/buadive-cursor/src/annotate.rs`

## What to do
Dark box, up to two lines, words written quickly, arrow drawn from the box to the edge of the item, then a pink outline. About 330 ms per note. Notes start as soon as the first item arrives, not after the whole answer. If Windows animations are off, show them at once.

## Done when
it looks like "How do I start here?" in the preview, and a screenshot test shows no note covering text on the test page.

## Learned

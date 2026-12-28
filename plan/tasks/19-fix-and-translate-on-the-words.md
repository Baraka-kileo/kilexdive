# 19. Fix and translate on the words

Size: large, split it first. Needs: [18](18-explain-a-page-on-the-page.md).

## Why
the best place for a correction is the word itself.

## Where
`crates/buadive-cursor/src/annotate.rs`, `crates/buadive-agent/src/executor.rs`

## What to do
Add two styles: `fix` (line through, right word above) and `over` (new text covering the old line, same size). Use the existing item text and position. Ask before changing real text, then change it with normal typing.

## Done when
three wrong words in a text box are marked, accepted with one click and corrected; a foreign menu shows English on each line.

## Learned

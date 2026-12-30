# 54. Answers look and sit like Skydive's

Size: medium.

## Why
The user asked for Skydive's way of writing on the screen instead of ours, and for a way to take an answer away.

## What Skydive does (seen in its launch video and in a user's recording)
- 1 to 3 short lines of white text, no card, no title.
- On an empty dark place: only the words. With something behind them: a small black rounded label.
- In the empty part of the window in use, beside the work. The words are written with a white dot at the end.
- Pointing at it shows an X at its upper left corner. Clicks go through it.

## Where
`crates/buadive-cursor/src/{caption.rs,bubble.rs}`, `crates/buadive-app/src/notch/answers.rs`, the LENGTH line in `crates/buadive-agent/src/prompt.rs`

## What to do
- All answers go through `caption.rs`. Bubbles are only for questions and "Undo".
- It goes when the X is pressed, or when the user clicks on after half of the reading time. A pointer left on it no longer keeps it for ever.
- Closing it also stops the voice.

## Done when
The tests pass, the pictures look right, and the user has closed an answer with the X.

## Learned
- Nothing of Skydive on a white empty page was found, so the black label is used there.

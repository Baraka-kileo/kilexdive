# 31. Send each remark to the right job

Size: medium. Needs: [30](30-background-worker.md), [07](07-pauses-do-not-start-a-new-job.md).

## Why
Skydive does this well: comments about the look went to the design chat, comments about the game to the build chat.

## Where
`crates/buadive-agent/src/agenda.rs`

## What to do
Match by names and words from each job record. If two fit, ask with buttons. Never guess on "stop": it stops all, "stop the train one" stops one.

## Done when
18 of 20 mixed remarks go to the right job and the other two are asked about.

## Learned

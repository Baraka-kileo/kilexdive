# 45. "Hey, remember this"

Size: medium. Needs: [07](07-pauses-do-not-start-a-new-job.md). Works better with 30 and 31.

## Why
While one job runs, the user says things like "remember this, we fix it later". Skydive notes it, carries on, and comes back to it. Today such a sentence interrupts the job or is lost.

## Where
`crates/buadive-agent/src/agenda.rs`, `crates/buadive-agent/src/task_record.rs`, `crates/buadive-app/src/notch.rs`

## What to do
"Remember this", "note that", "later", "don't forget" save the user's exact words, plus which app and job it was about, in a short list. The running job is not touched and no AI is needed. The notch says "Noted" for a second. When the job ends, offer: "You also wanted: … Do it now?" "What did I ask you to remember?" shows the list. Kept after a restart; removed when done or when the user says so.

## Done when
During a running job three things are noted without slowing or stopping it, and all three are offered afterwards in the user's own words.

## Learned

# 11. Continue after a restart

Size: medium. Needs: [10](10-keep-the-job-when-the-ai-starts-fresh.md).

## Why
Skydive slowed down after a long session and was fixed by a restart. A restart should cost nothing.

## Where
`crates/buadive-agent/src/task_record.rs`, `crates/buadive-core/src/paths.rs`

## What to do
Save the open job to one file in the app's own data folder after each step. On start, ask in the notch "Continue: …?". Delete it when the job is done or thrown away. Respect the excluded apps setting and never save typed passwords.

## Done when
closing the app in the middle of a job and opening it again offers to continue, with nothing said twice.

## Learned

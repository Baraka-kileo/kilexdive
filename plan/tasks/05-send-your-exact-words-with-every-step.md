# 05. Send your exact words with every step

Size: small. Needs: [04](04-do-not-wipe-the-request-on-actually.md).

## Why
`TaskRecord` stores every sentence in `source_utterances`, but `to_prompt_block` never sends them. After a wrong "new job" they are gone for the AI.

## Where
`crates/buadive-agent/src/task_record.rs` (`fn to_prompt_block`)

## What to do
Add a `[YOU SAID]` list with the finished sentences of this job, oldest first, newest last, repeats removed. If it passes 1,500 characters keep the first two and the newest ones, and say how many are left out.

## Done when
tests cover one sentence, many sentences and the length limit.

## Learned

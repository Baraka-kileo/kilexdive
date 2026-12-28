# 09. Ignore words heard in the wrong language

Size: small. Needs: [01](01-prove-the-untouched-code-builds-and-passes.md).

## Why
coughs were heard as Japanese; 8 of 73 requests in the log contained Japanese or Chinese characters.

## Where
`crates/buadive-voice/src/corrector.rs`

## What to do
If most letters belong to a writing system the user's chosen languages do not use, drop the sentence. Keep Arabic, Russian and Indonesian working.

## Done when
tests cover each supported language and three wrong ones.

## Learned

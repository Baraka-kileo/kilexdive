# What saves tokens, measured on 29 December 2026

Rule: a method goes in only when it was measured against the old one and gave no fewer right answers.
All tests ran through the same Claude connection the app uses, with made-up screens. No real task was done.

## Ways of remembering a 10-step job
Cost is in input tokens at full price: new x1.25, reused x0.05, written x5.

| Way | Sonnet right | cost | seconds | Haiku right | cost | seconds |
|---|---|---|---|---|---|---|
| Keep everything | 10/10 | 38,114 | 18.7 | 8/10 | 34,304 | 22.1 |
| Short notes, fresh start each step | 10/10 | 48,144 | 23.1 | 10/10 | 43,955 | 25.1 |
| AI summary after each step | 10/10 | 54,011 | 39.0 | 8/10 | 61,861 | 40.7 |
| **Only what changed (chosen)** | 10/10 | 11,982 | 16.1 | 9/10 | 11,977 | 12.1 |

One run each. One of the ten questions ("the item right before the last one") could be read in two ways,
and is most of the Haiku misses.

## Shorter instructions
22,613 -> 12,488 characters. Tips for one kind of app are sent only with a request that needs them.

| | right (12 jobs, last of 2 runs) | tokens per request |
|---|---|---|
| Sonnet, old | 11 | 11,304 |
| Sonnet, new | 11 | 6,733 |
| Haiku, old | 9 | 11,325 |
| Haiku, new | 11 | 6,754 |

Sonnet answer time, 4 jobs x 8: 1.54 s old, 1.38 s new, 32/32 right with both. Haiku takes longer per answer
with the new text, because it does more of the job in one answer.

## Interrupting
Claude stops within 0.03 s of an interrupt and keeps the conversation, also when cut off after 0.15 s.
The next request then read 87 new tokens and reused 12,167.

## Studied, not measured here
browser-use, Anthropic and Manus advice: keep old text unchanged so that it is reused at a discount,
pictures only when needed, summarise only near the limit of the conversation.

## Other AIs, only what changed (made-up 10-step job)

| | right | new tokens | seconds |
|---|---|---|---|
| OpenCode Big Pickle, everything, 3 runs | 28/30 | 68,530 | 170 |
| OpenCode Big Pickle, changes, 3 runs | 28/30 | 24,685 | 174 |
| OpenCode DeepSeek Flash, everything | 9/10 | 23,397 | 26.5 |
| OpenCode DeepSeek Flash, changes | 9/10 | 15,236 | 28.1 |

Not proven live: ChatGPT (the account was at its limit), Antigravity, Cursor, Kiro, Grok and API keys.

# How it should feel

You talk. It starts at once. You see where it is looking. The answer appears beside the thing you asked about. At the end you get a short report. You never have to repeat yourself.

## One request, from start to finish
Example: "Go on X, see if people say Skydive is slow, and tell me."

1. **Heard.** The words appear in the notch while you speak.
2. **Started.** It goes straight to the search page with a link. No clicking through menus.
3. **Reading.** It reads the page's text, not pictures. The pointer moves to what it is reading.
4. **Marking.** Each useful post gets a short note beside it, one after another.
5. **Report.** A small card: the answer in one sentence, up to three reasons, and how sure it is. Clicking a reason jumps to its post.
6. **Next.** The card stays until you close it or start something else. "Tell me more about the second one" works.

## Where the answer goes
| You ask | It does |
|---|---|
| Where is it? / How do I start? | Arrow and a few words beside each item, numbered |
| What does this say? | Marks the sentences and writes the point beside each |
| Which is best? | Marks the best, fades the rest, says why |
| Fix this / Translate this | Writes on the words themselves, then asks |
| Let me do it, guide me | One step at a time, waits for your click |
| Go and find out | Works, marks what it finds, then shows the report card |
| Do this | Does it, says one line. No long talk about what you can already see |
| Two things at once | Two rows in the notch, each with its own progress |

## How notes behave
1. Closest empty space, level with the item. If there is none, the edge of the screen with a longer arrow.
2. One at a time, about a third of a second each. The pointer becomes a dot and writes them.
3. At most 5 notes at once and 8 words in each. More than that becomes a report card.
4. They move with the page, and disappear when their item does.
5. Esc or "clear" removes everything. They also go when you start something new.

## Fast and cheap, same quality
| Idea | Why it helps |
|---|---|
| The AI sends `{"at":"e18","say":"Start here"}` and nothing else | About 20 tokens per note, and small models can do it |
| Our code does placing, drawing, following | No extra AI calls, so notes add almost no waiting |
| Instructions split into a short core plus the part for the app in use | Today's instructions are 22,810 characters for every kind of job |
| Links, files and app commands before clicks | One step instead of five |
| Page text before pictures | Pictures cost far more tokens |
| Actions start while the AI is still writing | Already in the code; keep it working |
| Simple step: small model. Hard or failed step: strong model | On this PC a small model took 1.4 s a step, a strong one 2.1 to 2.5 s |
| A job that worked is saved and replayed | No AI at all the second time |

## What we do not know yet
- Skydive's inner workings and memory are not public. What we copy is what can be seen.
- Our preview uses pages where every item is known. Real pages will have less clear space.
- Speed goals below are goals. Task 03 measures where we really start.

| Goal | Target |
|---|---|
| Something visible after you stop talking | under 0.3 s |
| First real action, simple request | under 1.5 s |
| First note after the AI starts answering | under 0.4 s |
| Notes covering text | 0 |
| Same request wrongly treated as a new one | fewer than 1 in 20 |

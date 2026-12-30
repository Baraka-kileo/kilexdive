# 50. A research tool in the app

The app searches the web and reads pages itself, with no browser tab, account or key, for every AI.

Done when:
- `research` is a tool the AI can call; the answer comes after it, never guessed beside it.
- Tests pass for each source, the relevance filter, refused local addresses, Stop, the deadline and the size cap.
- The live check (`research-live.yml`, or `buadive research "..."`) shows times and sizes.

Sources looked at: SearXNG and Firecrawl (AGPL, need a server), crawl4ai and trafilatura (Python),
open-webSearch and Jina reader (Node), ddgs (MIT, Python; its idea is used), dom_smoothie (MIT, a Rust
option if the own text reader proves too weak).

Learned:
- From one PC, DuckDuckGo lite answered 8 of 8; Mojeek and Brave refused programs (403); Bing web
  results were often unrelated; Bing News was good; Wikipedia limits fast repeats.

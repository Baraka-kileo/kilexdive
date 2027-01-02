# 72: a styled reply, next steps, sharper pictures

Asked by the user for version 39.

- Settings order: AI and speed, Voice, Control, Personalization, Look, Bar, Privacy, Storage, About.
- Step pictures are 1280 wide at quality 70. The small ones in the path are shrunk when they are read.
- The reply comes after the path: the result first, then words, cards with pictures, links, a table or a graph.
  The AI writes plain lines, the app draws them. It is told how only when something is to be found or shown.
- At most two next steps, as buttons. Nothing starts before one is pressed.
- Long messages stay in their bubble.
- A message that only tells a rule is never a job, also when it is said in two parts.
- A job that ends with a question is not shown as failed.

Card pictures: the page's own picture, only if our search led to that page; otherwise a picture search with the
strict filter, and the card says which site the picture is from.

Later, as its own task: a locked page for an answer that no ready style fits.

## Learned

- Bing keeps what it marks "explicit" on its own addresses, also with the strict filter. Only `mm.bing.net` is used.
- Three cards of 228 fit beside each other on Home. At 230 the third one drops to the next row.
- The AT-SPI state of a switch arrives a moment after the click. The live test waits for it.

## The chat and its path

The user still did not see the path in most chats. Of 200 saved tasks 7 had a full one.

- The path was hidden behind one line, and closing it once closed it for the tasks after it too. Now it is always
  open, and closing it closes only that one.
- A task without an action showed no path. Now it says what happened: answered, asked, or stopped before the first step.
- Home showed only the newest message. Now the whole chat stays, and "New task" or an hour of quiet begins a new one.
- Long answers are split: the first sentence stands out, then short paragraphs. The app does it, without the AI.

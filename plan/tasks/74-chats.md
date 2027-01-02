# 74: one chat, the pen, and questions at the top

What the user found in version 40, and agreed to for version 41.

- The small AI is off for everybody, and a choice in Settings. It knows only the words and the buttons, so in a conversation it pressed the wrong ones.
- Asking for the pen or a drawing is the permission to move the mouse for that, and to go on with it in the same app for ten minutes. The setting stays on and guards everything else. The AI never changes a setting. Only the user's own words count (`pen.rs`).
- What is typed in a chat stays in it, old ones too. "New chat" begins another one, and so does an hour of silence before something is said aloud. The AI hears the last messages of an old chat (`chats.rs`).
- The window with the chat stays open. The window behind it is read and photographed where it is, and comes forward only for a step that clicks, types, draws or opens something (`behind.rs`).
- Every yes or no comes from the bar at the top, with Yes and No. Questions that need words stay in the chat.
- A place in the timeline is called after what was done there, not after the look before it. Its time includes the thinking. Less than a second is not shown.

## Learned
- A covered window has to draw itself (`PrintWindow`). Some draw nothing, and an empty picture would be read as an empty page, so then the window comes forward.

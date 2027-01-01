# 70. The whole path of a task, with small pictures, and greetings

Size: M. After 69. The user approved the draft.

- One look for a task: the live picture on top while it works, the path below it. The quiet line is gone.
- The path shows every tool, the program, the time, what failed, and the websites of the answer. It comes from the app's own record (`buadive-core/src/done.rs`). No AI is asked, so it costs no tokens. Typed text is never in it.
- A small picture after each step that can be seen, with a ring where it clicked. On by default, switch and Delete in Settings, Storage. At most 50 MB, for 30 days. Private apps, and pages whose title says sign in, password or payment, are left out.
- Home greets by the hour, the day, the name and the last job (`companion/greet.rs`). No AI. Switch and name in Settings, Look.

Done when: tests pass, the pictures of the pages look right, and the user tried it.

# Custom instructions, host notes and memory

Two boxes tell the assistant what it should know in every request, without repeating it in each message: **Custom Instructions** in Settings → AI, for every conversation, and **AI Notes** in the host editor, for conversations on one host. **Memory** is what the assistant notes for itself across conversations (below). The two texts go to the assistant with a conversation's first message and stay in the conversation, so every request sends them to the model provider and they use part of the context window. Skills (`references/ai-settings.md`) suit long procedures better, because the assistant reads a skill only when a request needs it.

## Custom Instructions (Settings → AI)

Settings → AI → **Custom Instructions**, between Web Search and Skills. Good for preferences that hold everywhere: the language to answer in, the tone, how much to explain, the operating systems, shells and tools you use.

- Up to 32 KB of text (UTF-8 bytes), multi-line. Below the box: the size in bytes and an estimate of the tokens it adds to every request (about 4 characters a token). Text over the limit turns red, says how many bytes are allowed, and is not saved.
- It saves by itself a moment after you stop typing, when the box loses focus, and when you switch to another Settings tab or close Settings. There is no Save button.
- It syncs to your other devices with the settings.
- Every request carries it, in every conversation and in Compact. An edit reaches a conversation that is already open with its next message, which gets a divider above it, "Custom instructions updated" or "Custom instructions cleared"; the newest text counts. The earlier text stays in the conversation's context until it is compacted.

## AI Notes (host editor)

The host editor (`references/hosts-and-connecting.md`) has an **AI Notes** section after **Notes**. Good for what the assistant should know about that host: what runs there, important paths and services, what to avoid (for example "never restart postgresql during business hours").

- Up to 16 KB, with the same size and token estimate. Text over the limit keeps the host from being saved until it is shortened.
- The notes are part of the host: they save with **Save**, sync with the host, and are copied by **Duplicate** in the host's row menu. The host's **Notes** section is for you and never goes to the assistant; **AI Notes** does.
- Every request of a conversation on that host carries them: the session's host, or the conversation's host on a page. When a conversation moves to another host, its next message brings the new host's notes in place of the earlier ones. An edit reaches an open conversation with its next message, under a divider: "AI notes of <host> updated" or "AI notes of the host cleared".

## Memory (Settings → AI)

The assistant keeps short notes for later conversations, as Claude Code's auto memory does: what you ask it to remember ("remember that web-1 uses doas"), your corrections and preferences, and facts about your hosts and setup that it could not find by looking. Custom instructions and host notes are what you write; memories are what the assistant saves, and you can read and change them.

- A memory is global, or belongs to one host. Every new conversation starts with the global memories, and a conversation on a saved host or in a computer's local terminal also with the memories of that host or computer, so memories about other hosts stay out of it. The assistant saves your preferences and what holds everywhere as global memories, and what holds only on the host it works on (its paths, services, quirks) as memories of that host. A conversation on a quick-connect target, which is no saved host, or on a page without a host, has only the global memories.
- Each memory has a name and a few lines of text. A longer one, such as how a host is deployed, also has a description: conversations then start with just the description, and the assistant reads the text when it needs it.
- The global memories, and the memories of each host or computer, hold up to 16 KB each (UTF-8 bytes of the names, the descriptions, and the text of memories without one). The text of a memory with a description can take up to 16 KB on its own. When they are full, the assistant has to merge or delete some, or give a long one a description, before it saves another there.
- The assistant saves, reads, edits, replaces and deletes memories with its **Memory** tool, which runs without asking in every permission mode; the call shows in the conversation like any other tool.
- A conversation's memories go oldest first, the global ones before the host's. A memory saved during a conversation reaches new conversations, and the same conversation after it is compacted (`references/ai-models.md`). When a conversation is on a host whose memories it has not had yet, after a move or once the host has its first memories, its next message brings them.
- They are not for passwords, keys or tokens: like custom instructions, they go to the model provider.
- Where a memory differs from your custom instructions or a host's AI notes, those win.
- Settings → AI → **Memory** (or `/memory` in the input box) lists them by where they apply, each group with the space it takes: **Global**, **This Computer**, each host, other computers, and hosts deleted since. A memory with a description shows it, marked **Read when needed**. Click one to edit it; **Applies To** there moves it to another host or makes it global, and **Description** gives it a description. The trash button deletes one, **Add Memory** adds one, and **Delete All** deletes every memory. **Remember across conversations** turns memory off: the assistant then neither sees nor saves memories, and the saved ones are kept.
- Coding agents and scripts read and save the memories of saved SSH hosts with the `hatoba memory` command, while **Let coding agents and scripts use saved hosts** is on (`references/command-line.md`). The global memories stay with the assistant.
- Memories saved before host memories existed are global; move one that is about a single host with **Applies To**, or ask the assistant to. Deleting a host deletes its memories.
- Memories sync to your other devices with the vault, and so does the switch. A computer's memories sync too, but only conversations in that computer's local terminal start with them.

## How the assistant uses them

The assistant follows custom instructions and host notes, and where they differ from Hatoba's default rules (answering in your language, briefly, in Markdown, and so on), they win. What you ask for in a conversation takes precedence over both, but only in that conversation: to change them for good, edit them. They cannot change approvals: in manual mode, a call that asks still waits for you, whatever the text says. They are instructions, so write only what you mean the model to do, and leave out passwords, keys and tokens, since the text goes to the model provider.

If the assistant seems to ignore them, check that the text was saved (reopen Settings → AI or the host), that the conversation is on the host whose notes you edited, and whether the model is small or the instructions are long or contradict each other.

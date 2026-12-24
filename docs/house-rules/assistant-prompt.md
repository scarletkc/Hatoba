# The assistant's prompt and tool descriptions

Rules for everything the assistant's model reads. Stated only here.
[Judge like this](copy-and-ui.md#judge-like-this) applies here too.

- The prompt holds the context, how to choose tools, and rules that span tools. A tool description
  holds what the tool does, its limits with exact numbers, its preconditions, and what to do when it
  fails. Lists of allowed values go in the schema. Nothing is said in both places (#105, #242).
- The same goes for the notes in the messages. The prompt says what a note marks and what to do
  about it, and the note says what holds at that message, such as which host earlier output came
  from.
- Every statement holds in every permission mode, and the prompt names no value that a user setting
  decides: the current value arrives as a note in the messages (#160).
- Plain words by default: no IMPORTANT, MUST or capitals for emphasis, and no extra line that
  restates a rule more firmly. A rule the model missed is a gap to close in plain words. Capitals
  are kept for a request that has the model write from another side than the conversation's, where
  mixing the two up gives a wrong result, such as a suggestion written as the user: it opens with a
  label in capitals, such as `[SUGGESTION MODE: …]`, and the NOT that keeps the two sides apart may
  be in capitals too (#679).
- No prompt variants per model.
- No variants per place either. One system prompt and one set of tool definitions serve SSH, local
  shells, Telnet, serial ports, a dropped connection and no terminal at all. A note in the messages
  says where the conversation is, what differs there and which tools work. A new kind of session
  adds text to that note, not a variant of the prompt or of a tool.
- Only a user's setting or a model switch changes which tools a request offers. A tool that can't
  run where the conversation is stays in the list, and its call fails before any approval card, with
  an error that says what to do instead. A list that changes with the tab or the connection loses
  the prompt cache and the thinking that newer Claude models check against it, and the model loses
  track of what it can do. Codex keeps its shell tools without an environment too.
- One request format per protocol. Don't add a second way to send a request, or a retry in another
  format, for the few models or services that refuse what the rest accept: each one is a path to
  maintain and test. Chat Completions sends a message's notes and what the user sent as two `user`
  messages. Some Mistral and Gemma chat templates refuse that, and Hatoba doesn't join them (#704).
  A retry that only leaves out an optional field a service refuses, such as `stream_options`, is
  fine.
- Explain only what the request offers. The prompt explained `<mcp_tools>` even when no tools were
  deferred, and models told users that tools were missing (#336).
- Names and parameters mean what a model expects: `read_terminal` with `lines: 5` returns the last
  five lines. One concept gets one word: memory notes and the `memory` tool both say `scope` (#276).
- A prompt change starts from a real model mistake, a false statement or a repeated fact. A
  reviewer's "this could be spoofed" is not a reason to add text.

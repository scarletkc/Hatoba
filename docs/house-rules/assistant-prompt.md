# The assistant's prompt and tool descriptions

Rules for everything the assistant's model reads. Stated only here.
[Judge like this](copy-and-ui.md#judge-like-this) applies here too.

- The prompt holds the context, how to choose tools, and rules that span tools. A tool description
  holds what the tool does, its limits with exact numbers, its preconditions, and what to do when it
  fails. Lists of allowed values go in the schema. Nothing is said in both places (#105, #242).
- Every statement holds in every permission mode, and the prompt names no value that a user setting
  decides: the current value arrives as a note in the messages (#160).
- Plain words by default: no IMPORTANT, MUST or capitals for emphasis, and no extra line that
  restates a rule more firmly. A rule the model missed is a gap to close in plain words. Capitals
  are kept for a request that has the model write from another side than the conversation's, where
  mixing the two up gives a wrong result, such as a suggestion written as the user: it opens with a
  label in capitals, such as `[SUGGESTION MODE: …]`, and the NOT that keeps the two sides apart may
  be in capitals too (#679).
- No prompt variants per model.
- Explain only what is active. The prompt explained `<mcp_tools>` even when no tools were deferred,
  and models told users that tools were missing (#336).
- Names and parameters mean what a model expects: `read_terminal` with `lines: 5` returns the last
  five lines. One concept gets one word: memory notes and the `memory` tool both say `scope` (#276).
- A prompt change starts from a real model mistake, a false statement or a repeated fact. A
  reviewer's "this could be spoofed" is not a reason to add text.

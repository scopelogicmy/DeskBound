# Chat interaction design notes

## Public references consulted

- [T3 Code `ChatView.tsx`](https://github.com/pingdotgg/t3code/blob/main/apps/web/src/components/ChatView.tsx) is a large conversation view. Its public structure includes distinct message, user content, assistant markdown, command status, tool/turn process, and input components. DeskBound borrows the broad interaction pattern of a single chronological conversation, readable speaker identity, and a persistent input area. It does not reuse T3 Code source, protocol, packages, or behavior.
- [DeepSeek Harness repository](https://github.com/deepseek-ai/DeepSeek-Harness) exposes a modular chat UI in `packages/client/ui-chat/src/client/chat/` and conversation/input UI in `packages/client/ui-conversation/src/client/skeleton/`. The public component names include `ChatView`, `MessageItem`, `CommandStatusRow`, `ConversationMainPanel`, and `InputBar`. These informed the separation of conversation messages, compact activity, and a stable composer. DeskBound does not import its code or dependencies.

The references provide product and component organization cues, not contracts for DeskBound. DeskBound's Rust protocol remains authoritative for which actions are supported.

## DeskBound behavior

- Conversation is the main task surface: a chronological, selectable transcript uses remaining vertical space between the fixed workspace header/tabs and the reply composer.
- User, agent, and DeskBound messages have explicit speaker labels, readable wrapping, and message spacing. Tool activity is collapsed by default; output remains available through bounded pages.
- The one primary reply action maps to `ContinueConversation`. It starts a subsequent run only after all runs in the thread are terminal. While a run is active, the user's saved draft remains visible and Send is disabled. The UI does not imply live steering or session resumption.
- Stop controls remain in the conversation header while a task can be stopped, including a clear choice between stopping the selected task and stopping its descendants too.
- Notes remain optional and explicitly say “record only”; they use `SendMessage` and never imply that the agent will act on them.
- Search, paging, follow-live, jump-to-latest, and full recorded output stay available. Scroll position is not forced to the bottom unless follow-live is on.
- Run history, base revision selection, and continuation provenance are advanced details. The initial task prompt is shown from the task specification when it is absent from the fetched transcript; it is not added to message history.
- The transcript does not invent provider steering, streaming, imported history, or session resume. Shared application text sizing and 40 px control sizing continue to come from the native theme.

## Verification boundary

This is a source-level design record. It does not claim that the UI was driven by a person, that selection/IME/accessibility behavior has been tested, or that public reference behavior establishes real-provider compatibility.

## Enlarged composer correction

The initial fixed transcript reserve and the first default-height bottom panel both clipped Send at 125%. The composer now reserves a metric-based exact panel height before rendering conversation tools. Its main surface contains the reply textarea and one action row. Record-only notes and technical run context move into a scrollable More menu. This keeps optional content from changing the reply panel height. Native verification is required; compilation alone does not prove this arrangement fits.

# Conversation reference review, 2026-11-27

## Evidence

Compared the supplied dark conversation screenshot at `/Users/moose/.t3/userdata/attachments/91ccef4e-c489-43b0-9975-4063720cd11b-e174cbba-8e14-470a-a031-1149c1bf3c5d.png` with all four captures in `artifacts/experience-reference-final-native/`. The capture report describes a synthetic fixture with six messages, not an actual provider conversation. No provider turn, keyboard input, or pointer interaction is represented.

The final capture set and SHA-256 values are:

| Window size / scale | Capture | SHA-256 |
| --- | --- | --- |
| 1024×768 / 1.0 | `1024-768-reference-chat-1.0.png` | `0891da9bace149b972fffdbfb110eba3362f16e4ab4c9afab95d9214444580b2` |
| 1280×800 / 1.0 | `1280-800-reference-chat-1.0.png` | `50be5c2f5038c6a6df0f6aac9986e754ad3d390e29404f0e1abcd25df6738886` |
| 1280×800 / 1.25 | `1280-800-reference-chat-1.25.png` | `17d12bbb2f3f0efde5784a94dcb7be5ff88c557adfb15679167b46e1c39e70d5` |
| 1500×905 / 1.0 | `1500-905-reference-chat-1.0.png` | `05f274e57e37b76858a0ab5c125c27682e3ba9362c9ea73b653d5aaf9192fb9c` |

The capture report SHA-256 is `e324bfafa802b03a7a9cf0922a3c6c1359388c19de7212067eb84818a608b808`. It records source revision `ac2615bb6ba887a8ebf5ce8493e8a46d56d77013`. Desktop and service executable hashes are `2a3695551671bcd86641b3473a26f7719802c9b83a9a17490ea5a42dd282ebb8` and `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`; both match `artifacts/experience-package.json`, `target/release`, and the packaged app binaries.

## Visual comparison

The captures reproduce the main conversation cues visible in the supplied reference: a dark blue-slate canvas, light text with readable contrast, right-aligned muted-blue user bubbles, and agent replies rendered as ordinary unboxed prose. Conversation content is compact and leaves broad horizontal margins. The navigation rail stays visually quieter than the selected conversation, while the task title and status occupy a distinct header above the message area. At all four sizes the bottom composer remains inside the window, with the message field above a separate row for Options and the reply/send affordances.

The 1280×800 and 1500×905 captures show the clearest spacing match: the user bubble is inset from the main panel edges, and agent text spans the available content width without a card background. The 1280×800 scale-1.25 capture keeps the top navigation, task/sidebar structure, and composer within the window at enlarged text size. In the 1024×768 capture, the conversation shows only a clipped sliver of the preceding message under the search/follow-live row. This is consistent with the fixture being scrolled to its latest messages; the still image alone does not establish a layout defect or prove scroll behavior.

## Remaining differences and limits

- Native DeskBound adds product chrome absent from the supplied conversation crop: the project connection header, New task/Office/Work/Display controls, task list, interrupted-state label, Overview/Conversation/Changes tabs, and Search/Follow live controls. These controls reduce the vertical space available to the transcript.
- Agent messages carry a visible `Agent` label. The reference crop presents the assistant prose without that repeated label. The reference also does not show a task title, interrupted state, search, or follow-live controls in its conversation area.
- The composer presents `Message the agent…`, Options, `Write a reply`, and a disabled Send control. This is visually aligned in function with the reference's familiar chat entry pattern, though the capture does not exercise typing, keyboard submission, focus, or button behavior.
- Fixture text demonstrates paragraphs and a simple bulleted list. It does not show full Markdown fidelity: bold text and basic lists/code are supported, but these captures do not establish complete Markdown rendering or any provider-specific formatting.
- The 1024×768 top-clipped message merits a live scroll check if transcript scrolling is under review. Captures alone cannot determine whether the message was naturally cut off by the bottom scroll position or whether clipping persists during user navigation.

This is a visual comparison of still captures only. It makes no claim about UI latency, native input, provider compatibility, or usability with live conversations. The capture fixture is explicitly synthetic and contains six messages.

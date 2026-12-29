# Changes

## 0.1.2

The gate decides exactly as before.

- New screens. Every screen now shows the same picture: the company on the left, the outside world on the
  right, and the gate between them. A line shows a value on its way, and its colour says who wrote it.
- The screens are white and black. Colour is left for what needs attention.
- The gate is drawn as five strokes, one for each promise. A promise that does not hold leaves a gap, also in
  the small mark at the top of every screen.
- The screens have their own typeface, Anek Latin, built into the program. Nothing is loaded from the internet.

## 0.1.1

The gate decides exactly as in 0.1.0.

- Kept can be listed in the [MCP Registry](https://registry.modelcontextprotocol.io), where programs look
  for MCP servers. `server.json` describes it, and each release registers itself.
- The text on PyPI shows how to connect an agent that can only start a local program.

## 0.1.0

The first version.

- The gate: MCP in both directions, five promises, approvals by named staff, a log that shows if it was
  changed, and a watch mode that stops nothing.
- The screens: stories, promises, waiting requests, activity, and trying a change on past activity.
- Yes or no in a terminal, with `keptgate waiting`, for staff who do not want to open the screens.
- A Python package with the program inside, so `pip` installs Kept without Rust. It also has the part for
  tools that are Python functions, and can start the gate itself.
- `may_have_no_destination` for tools such as a calendar event without guests, and `unseen` for files and
  invitations that the gate cannot look into. Both came out of testing Kept on AgentDojo.
- AgentDojo, a public test: 949 attacks and 97 normal tasks, with every result saved and compared.
- Attack scripts, normal work, and a tool that breaks the gate on purpose to test the tests.

Settings, the file format of the log and the screens can still change before 1.0.

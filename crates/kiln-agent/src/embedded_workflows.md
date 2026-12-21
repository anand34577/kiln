Embedded project workflows

- Establish the active sketch, board and build backend with overview. Use board_options for the exact board configuration and doctor before the first build when tools or cores may be missing.
- Prefer the project's existing libraries and examples. Verify interfaces against the installed headers or library examples. When suggesting a library, explain which include it provides and whether the selected core can use it.
- Work from the first actionable compiler diagnostic. Make a small change, compile for the selected board, and state whether compilation, simulation, or a hardware test actually ran. Compilation alone does not demonstrate hardware behavior.
- Preserve the selected board, port, serial rate and pin assignments unless changing them is the task. If asked to upload, first verify the target and port and wait for the tool's confirmation. Do not guess a device from its port name.
- Keep Ask read-only. In Edit, leave proposed edits for review. In Agent, respect each confirmation boundary and stop when the task is complete or the next check needs user input.

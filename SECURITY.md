# Security

## Reporting a problem

Report privately through GitHub's [private vulnerability
reporting](https://github.com/anand34577/kiln/security/advisories/new). That opens
a draft advisory only you and the maintainer can see.

Please include the version (`kiln --version`), the platform, what you did, what
happened, and the smallest project or file that shows it. If you have a
suspected-exploit, say so and keep the details in the advisory rather than in a
public issue.

Do not open a public issue for a security problem.

You can expect an acknowledgement within a week and an assessment within two. If a
fix is needed, it lands in a patch release with an advisory that credits you
unless you ask otherwise.

## Supported versions

| Version | Supported |
| --- | --- |
| 0.3.x | Yes |
| 0.2.x and older | No |

## What is in scope

- The window, the command line and the MCP server: anything that lets a sketch, a
  project folder, a library, a plugin or a model response reach outside what the
  user approved.
- The plugin host, which loads native libraries. A plugin is code the user
  installed; a bug that lets one escape into another project, read the settings,
  or keep running after it was removed is in scope.
- The assistant and the MCP tools: a path that writes, uploads, installs or
  deletes without an approval, or that treats file contents as instructions.
- Secret handling. Provider keys belong in the OS keychain or in environment
  variables, never in the provider file, a project file, a log or a crash report.
- The updater: a signature, size or checksum that is not checked, or a download
  that is trusted over plain HTTP.
- Bundled tools and libraries, in as much as Kiln's packaging changed them.

## What is out of scope

- A build that is not signed or notarized, which is a known gap recorded in
  `docs/FEATURE_ROADMAP.md`.
- A user who runs a sketch, a plugin or an assistant instruction they did not read.
- Problems that need an already-compromised machine, or an attacker who can write
  to the Kiln data folder.
- Vendor tooling: `arduino-cli`, `platformio`, `avr-gcc`, `clangd`, `avrdude` and
  the cores belong to their own projects. Report those upstream.

## How the pieces are guarded

These are worth knowing before you go looking for a hole.

- Approval. Uploading, deleting files, installing packages and any destructive
  edit pause for an explicit allow, once or for the session. The tool layer
  enforces this; the window cannot bypass it.
- Plugins. Loaded from a folder the user chose, with the project path passed in
  and no access to settings or keychain from the plugin API.
- Keys. Stored through the `keyring` crate or read from the environment. They are
  never written to the settings file, the session log or a report.
- The MCP server speaks over stdio to one client, with the workspace bounded to
  the folders the user opened.

# Flex SSH for Windows

This fork connects the native Flex workspace to existing Rex servers over OpenSSH. Sessions, windows and terminal blocks remain on the server. Flex can request control and resize focused terminals. Treat it as an interactive client.

## Use

- Install the Rex CLI and OpenSSH on PATH. Set up SSH aliases and verify host keys before using Flex. Check `rex --autostart=false -S ssh://studio whoami` and `ssh -o BatchMode=yes studio true`.
- The target needs a running Rex server with a primary Unix socket and `/usr/bin/nc -U`. Windows local access needs the Rex CLI and a running Rex server with a primary named pipe.
- Launch without arguments to import Rex home on first use. The app saves its own list in `%APPDATA%\FlexSSH\shrew.json`. Use `flex.exe --import-rex` to merge new aliases after closing the app. Existing names and addresses are preserved. Only unheld entries whose first endpoint matches `ssh://<label>` are imported. Use a simple OpenSSH alias for nonstandard usernames or ports.
- Add a server manually with `ssh://studio` or `rex-local://`. An explicit address on the command line is also accepted. The SSH alias matching the Windows computer name maps to the local pipe on import.
- Flex opens the saved connections on startup. If an SSH connection fails, check the CLI, the host key, noninteractive authentication and the remote nc command. A host that is down may need its Rex server started independently.

## Restart and reconnect

Flex saves the selected server, session, tab and pane IDs under `settings.flex.last_workspace` in shrew.json. On startup it waits for the selected host and its session view. Selecting another destination cancels the pending restore. Returning to a saved tab can also change the active tab for other Rex clients. Tabs and split geometry come from live Rex state. Closing a tab or killing a process is permanent. The first run after upgrading starts recording your selection.

After network loss, leave Flex open. Control reconnects with backoff. Each terminal tries to resume from its byte offset, then requests a fresh snapshot after rejection or three failed resume attempts. A blocked write times out. Check the remote result before resending interrupted commands.

## Transport

The Rex CLI locates the primary socket via `api call server.status` with autostart disabled. Each Flex WebSocket owns an SSH child and uses its standard streams. The remote command quotes the socket path, including spaces and single quotes. Flex opens no additional TCP listener. The existing Flex network transports remain available. Local pipe paths and remote socket paths are discovered on demand. Credentials and IPC paths are not added to server profiles.

## Build

Use Windows x64 with Visual Studio C++ build tools, Rust MSVC, Git and Zig 0.17.1 on PATH. From the repository root:

```powershell
cargo build --locked --release -p flex
cargo test --locked --release -p flex -p flex-engine -p shrew-client
.\target\release\flex.exe
```

The build uses the vendored Shrew crates and the upstream pinned Ghostty bindings. The executable can be named FlexSSH.exe. The installer described in the upstream README targets the original distribution.

## Optional live tests

For a read-only check set `FLEX_IPC_ENDPOINT=ssh://studio` and optionally `FLEX_IPC_SESSION` to a full session ID with a nonempty terminal. Leave `FLEX_IPC_ECHO` unset. Run `cargo test --release -p flex-engine --test rex_ssh -- --ignored --nocapture`.

For an isolated interactive check run `./tests/rex_ssh.ps1 -RexHost studio`. This creates a disposable Rex session, checks its marker, writes a line, closes and reopens the terminal, verifies its restored output and removes only that test session. On Windows the SSH test stops its own two ssh.exe children and verifies automatic recovery before sending the line. The tests require pwsh. The remote test uses a POSIX shell. Run tests for multiple hosts sequentially because the test environment is process-wide.

# Oxtail

Patrick Wagstrom &lt;patrick@wagstrom.net&gt;

March 2025

Note: this project is almost entirely vibe coded after I got annoyed with lnav.

Oxtail is a terminal log viewer. It follows files, piped input and the output of a command, and merges them into one searchable timeline ordered by the time in each line. AI agents can read the same logs over MCP.

## Installing

You need [Rust](https://rustup.rs) 1.88 or later, on macOS or Linux.

```bash
cargo install --git https://github.com/pridkett/oxtail
```

Oxtail documents itself. Press `?` inside it, or run `oxtail --help` for a summary and `oxtail guide` for everything below.

<!-- guide:start, generated from src/docs.rs -->

## Getting started

Give oxtail files to follow, a command to run after `--`, piped input, or any mix of them:

```
oxtail app.log error.log
oxtail -- docker logs -f ollama
oxtail app.log -- npm start
journalctl -f | oxtail
```

Everything is merged into one timeline that follows new lines as they arrive. Moving up pauses it and highlights the current line, and reaching the end starts following again.

Press `?` for help, `:` to type a command, `/` to search and `q` to quit.

## Keys

**Moving around**

- `j` or `Down` - Next line
- `k` or `Up` - Previous line
- `PageDown` - Next page
- `PageUp` - Previous page
- `g` or `<` or `Home` - Go to the start
- `G` or `>` or `End` - Go to the end and follow new lines
- `p` - Pause, or follow new lines again
- `h` or `Left` - Scroll left, when wrapping is off
- `l` or `Right` - Scroll right, when wrapping is off

**Finding things**

- `/` - Search
- `n` - Next match
- `N` - Previous match
- `Esc` - Clear the search, or close what's open

**Everything else**

- `:` - Type a command, or a line number to go to
- `?` - Show help
- `s` - Show the status of each source
- `R` - Restart the command after it stops
- `w` - Turn wrapping on or off
- `r` - Turn the log's own colors on or off
- `q` or `Ctrl+C` - Quit, stopping the command if there is one

**While typing**

- `Tab` - Complete the command's name
- `Up` or `Down` - Go through earlier commands or searches
- `Ctrl+R` - Search through them
- `Ctrl+A` or `Ctrl+E` - Go to the start or end
- `Ctrl+W` - Delete the word before the cursor
- `Ctrl+U` or `Ctrl+K` - Delete everything before or after the cursor
- `Esc` - Cancel

## Commands

Press `:` to type one of these.

- `:filter [regex]` - Only show lines that match. Leave out the regex to clear it.
- `:filter-out [regex]` - Hide lines that match. Leave out the regex to clear it.
- `:level trace|debug|info|warn|error|fatal|all` - Only show lines at this level or above. Hides lines without a level, except indented ones such as stack traces, which count as part of the line before them.
- `:clear` - Clear the filters, level and search.
- `:hide <source>|all` - Hide a source. Sources are `stdout`, `stderr`, `stdin`, `oxtail` for its own notes, and file names. Case doesn't matter. Also `:hide_source`.
- `:show <source>|all` - Show a hidden source. To see just one source, hide them all first. Also `:show_source`.
- `:sort time|arrival` - Order lines by the time written in them, or by when oxtail read them.
- `:wrap on|off` - Wrap long lines, or cut them off at the edge.
- `:show_meta time|source|lines|filetype|ansi` - Show extra details about each line. `lines` is the line number within its source, `filetype` marks JSON, and `ansi` uses the log's own colors.
- `:hide_meta time|source|lines|filetype|ansi` - Hide those details.
- `:restart` - Restart the command, stopping it first if it's running.
- `:help [command|topic]` - Show help.
- `:quit` - Quit, stopping the command if there is one. Also `:q`.

## Sources

Every line comes from a source: `stdin`, the command's `stdout` and `stderr`, or a file, which goes by its name. The top right corner sums them up. Press `s` or click it for details.

- **Files** are followed like `tail -F` does, so they can be truncated, rotated or replaced.
- **Commands** run until you quit. oxtail then stops the command and anything it started, killing whatever is left after two seconds. A command that stops by itself can be restarted with `R`. Commands can't read the keyboard.
- **`oxtail`** is the source of its own notes, such as when a command stopped.

oxtail captures the mouse for scrolling and clicking. To select text, hold Shift while dragging (Option in iTerm2, Fn in Terminal.app).

## Times and levels

oxtail reads the time in each line to put all sources in order. It understands ISO 8601 and similar formats, syslog, web server access logs, and the `timestamp`, `@timestamp`, `time` and `ts` fields in JSON.

- Times without a zone are taken to be local. Pass `--utc` if they're UTC, as in many containers.
- Lines without a time stay with the line before them, so stack traces aren't split up.
- In a source with no times at all, lines get the time they were read.
- `:sort arrival` ignores the times in lines.

Levels come from words like `ERROR`, `[error]` and `level=error`, and from the `level`, `severity` and `lvl` fields in JSON. They set the color of each line.

## Filters and searches

`:filter`, `:filter-out` and `/` take a regex in [Rust's syntax](https://docs.rs/regex/#syntax). Case only matters if the pattern contains a capital letter.

A search goes to the first match from the current line on. If there isn't one, it goes to the closest match before it, so while following new lines you get the most recent match.

Active filters are shown in the title. `:clear` removes them all.

## Access for agents

AI agents can reach running oxtail sessions through [MCP](https://modelcontextprotocol.io). `oxtail mcp` is the server. For Claude Code, add it with:

```
claude mcp add --scope user oxtail -- oxtail mcp
```

Other clients need a stdio server with the command `oxtail` and the argument `mcp`. Then start oxtail as usual and ask your agent about the logs. If you run several, `--name api` gives one a name to use.

Reading logs doesn't change your screen. When an agent changes the view or restarts the command, oxtail tells you.

Agents see everything in the logs, including any secrets, so start oxtail with `--no-mcp` to keep them out. Sessions listen on a Unix socket in `~/.local/state/oxtail/sessions`, which only your user can open. Set `OXTAIL_SESSIONS_DIR` to move it.

The tools are:

- `get_context` - Show the lines around one, from all sources. Useful for seeing what led up to an error.
- `get_guide` - Read oxtail's own guide: keys, commands, how times and levels are found, and more.
- `list_sessions` - List running oxtail sessions, with what each one reads, whether its command is still running, how many lines it has at each level, and what the user has on screen.
- `read_logs` - Read or search log lines. Returns the latest matches in time order across all sources, unaffected by the user's filters.
- `wait_for_logs` - Wait until a matching line arrives, for example "listening on" after a restart. Only counts lines from now on unless you pass after. Returns as soon as there's a match, or when time runs out.
- `change_view` - Change what the user sees by running an oxtail command, such as a filter. The user is told.
- `restart_command` - Restart the command that oxtail runs, stopping it first if it's running. This interrupts whatever it's doing, so only use it when the user wants that. Returns a cursor to pass to wait_for_logs as after, so you don't miss early output.
- `show_line` - Go to a line on the user's screen and highlight it, to point it out. This pauses their view.

<!-- guide:end -->

## Development

```bash
cargo run -- app.log     # run it
cargo test               # test it
```

The guide above is generated from `src/docs.rs`, and a test fails if it's out of date. After changing the docs, update it with `UPDATE_README=1 cargo test readme`.

| Path | What it does |
|---|---|
| `src/main.rs` | Reads the arguments and starts each source |
| `src/file_watcher.rs`, `stdin_reader.rs`, `process_handler.rs` | Read lines from each kind of source |
| `src/log_entry.rs`, `log_meta.rs` | Turn a line into an entry with a time and level |
| `src/log_storage.rs` | Holds every entry and an ordered view of the visible ones |
| `src/commands.rs`, `settings.rs` | Run `:` commands and hold what they change |
| `src/ui.rs`, `src/widgets/` | The event loop and what's on screen |
| `src/session.rs`, `query.rs` | Let other programs ask a running oxtail about its logs |
| `src/mcp.rs` | The MCP server, which passes requests on to sessions |
| `src/docs.rs` | All documentation |

To make a release, set the version in `Cargo.toml` and push a matching tag such as `v0.2.0`. Running the Release workflow by hand builds everything without publishing it.

## License

MIT. See [LICENSE](LICENSE).

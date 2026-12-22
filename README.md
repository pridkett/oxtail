# Oxtail

Patrick Wagstrom &lt;patrick@wagstrom.net&gt;

March 2025

Note: this project is almost entirely vibe coded after I got annoyed with lnav.

Oxtail is a terminal user interface application for viewing logs. It uses [ratatui](https://github.com/ratatui-org/ratatui) for rendering and supports both keyboard and mouse input for scrolling through logs.

## Features

- Displays logs in a scrollable window.
- Scroll using keyboard input (Up/Down, PageUp/PageDown).
- Scroll using mouse wheel events (scroll up/down).
- Command mode for filtering and customizing the display.

## Command Mode

Press `:` to enter command mode, where you can type commands to modify the display:

- `:show_source stdout/stderr/stdin/<filename>/all` - Show logs from the specified source.
- `:hide_source stdout/stderr/stdin/<filename>/all` - Hide logs from the specified source.
- `:show_meta time/source/lines/filetype` - Show the specified metadata.
- `:hide_meta time/source/lines/filetype` - Hide the specified metadata.
- `:filter <regex>` - Only show lines that match. Leave out the regex to clear it.
- `:filter-out <regex>` - Hide lines that match. Leave out the regex to clear it.
- `:level trace/debug/info/warn/error/fatal/all` - Only show lines at this level or above. Lines without a level are hidden.
- `:sort time/arrival` - Order lines by the time written in them (the default) or by when oxtail read them.
- `:wrap on/off` - Wrap long lines (the default) or cut them off at the edge.
- `:clear` - Clear the filters, level and the search.
- `:restart` - Restart the command, stopping it first if it's still running.
- `:q` or `:quit` - Exit the application.

Command mode features include:
- Command history navigation with up/down arrow keys
- Text editing with left/right arrow keys and cursor positioning
- Readline-like bindings:
  - Ctrl+A: Move to start of line
  - Ctrl+E: Move to end of line
  - Ctrl+K: Kill (delete) to end of line
  - Ctrl+U: Kill to beginning of line
  - Ctrl+W: Delete word backward
  - Ctrl+R: Reverse search through command history

## Times and levels

Oxtail reads the time in each line and uses it to merge all your sources into one timeline. It understands ISO 8601 and similar formats, syslog, web server access logs, and common JSON fields. Times without a zone are taken to be local, or UTC if you pass `--utc`, which helps with containers. Lines without a time stay with the line before them, so stack traces aren't split up.

Levels are read from words like `ERROR`, `[error]` and `level=error`, and from JSON.

## Usage

Build and run the application with Cargo. Make sure to provide the required arguments as per the application's help.

```bash
cargo run -- <CMD>...
```

## Keyboard Controls

- `q` or Ctrl+C - Quit the application, stopping the command if there is one
- `:` - Enter command mode. Type a number to jump to that line.
- `ESC` - Exit command mode
- `j`/`k` or Down/Up - Move one line
- PageDown/PageUp - Move one page
- `g`/`G` or Home/End - Jump to the start or end
- `/` - Search with a regex. `n` and `N` go to the next and previous match, `ESC` clears the highlight.
- `s` - Show the status of each source. Clicking the summary in the top right does the same.
- `R` - Restart the command after it stops
- `p` - Pause, or go back to following new lines
- `w` - Turn wrapping of long lines on or off
- `h`/`l` or Left/Right - Scroll sideways when wrapping is off
- `r` - Show or hide the log's own colors
- Mouse wheel - Scroll up/down

Filters and searches ignore case unless the pattern contains a capital letter.

Moving up pauses the view and highlights the current line. Reaching the end starts following again.

Oxtail captures the mouse, so hold Shift (Option in iTerm2, Fn in Terminal.app) while dragging to select text.

## Setup

Install dependencies and build the project with:

```bash
cargo build
```

Then, run the application with:

```bash
cargo run -- <CMD>...
```

## License

MIT. See [LICENSE](LICENSE).

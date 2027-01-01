<div align="center">
  <h1><code>journald-tui</code></h1>

  <p>
    <strong>A lightweight TUI for viewing and navigating systemd-journald logs in real time.</strong>
  </p>
</div>

It shows a live view of recent journal entries with a details panel, search,
sorting, and a couple of small quality of life features.

<div align="center">
  <img src="screenshots/Screenshot_20270101_090451.png" alt="journald-tui screenshot" width="800">
</div>

### Requirements
* A linux distribution with systemd
* Rust (`cargo`,`rustc`)
* `systemd-libs` or whatever your distro calls it

Rust edition 2024 is used, so you'll need Rust 1.85 or newer. The libsystemd
package name varies by distro:

On Debian/Ubuntu:

```sh
sudo apt install libsystemd-dev
```

On Fedora:

```sh
sudo dnf install systemd-devel
```

On Arch:

```sh
sudo pacman -S systemd-libs
```

### Compile and run
```
git clone https://www.github.com/Devel08/journald-tui.git
cd journald-tui
cargo run --release
```
You can also install `journald-tui` with the following snippet:
```
git clone https://www.github.com/Devel08/journald-tui.git
cd journald-tui
cargo build --release
cp ./target/release/journald-tui /usr/bin/
```

## Usage

By default it shows the last ~100 journal entries and follows new ones as they
arrive.

| Key | What it does |
| --- | --- |
| `Up` / `Down` | Move the selection |
| `/` | Start typing a search query |
| `Enter` | Finish editing the query (filter stays applied) |
| `Esc` | Clear the query and stop searching |
| `g` | Toggle global search over the whole journal |
| `f` | Toggle autofollow (jump to the newest matching entry) |
| `y` | Copy the selected message to the clipboard |
| `q` | Quit |

The mouse works too: scroll to move, click a row to select it, and click a
column header to sort by that column.

### Searching

Typing after `/` filters the entries already loaded, while you type. To search
the entire journal instead, enter the query and press `g`. It scans from the
beginning of the journal, so the first results can take a moment to show up.
Press `g` again to go back to the live tail.

A plain string is matched against the message (case-sensitive for now). You
can also build a query out of comma-separated `key:value` pairs, all of which
have to match for an entry to be shown:

| Key | Matches against |
| --- | --- |
| `message` | Log message |
| `unit` | systemd unit (`_SYSTEMD_UNIT`) |
| `process` | Process name |
| `hostname` | Hostname |
| `timestamp` | Displayed timestamp, in `dd.mm.yyyy hh:mm:ss` format |

For example:

```
unit:sshd,message:Accepted
```

Values match as substrings, so the above finds SSH entries containing
"Accepted" and nothing else. Quotes around values are stripped, and if the
query doesn't parse as a list of `key:value` pairs it falls back to a plain
message match.

## Configuration

On first run it creates `~/.config/journald-tui/config.toml` (or under
`$XDG_CONFIG_HOME` if set) with the default theme:

```toml
[theme]
header_bg = "lightblue"
header_fg = "black"
selected_bg = "darkgray"

priority_critical_fg = "red"
priority_warning_fg = "lightyellow"
priority_normal_fg = "gray"

metadata_label_fg = "cyan"
status_bar_bg = "gray"
status_bar_fg = "black"
```

Colors use ratatui's names (`black`, `red`, `lightblue`, `darkgray`, and so
on). Priorities 0-3 (emergency through error) use the critical color, 4
(warning) uses the warning color, and everything else uses the normal color.
If the file fails to parse, the error is printed and the defaults are used.

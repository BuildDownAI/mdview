# mdview

`mdview` is a native terminal Markdown viewer with styled rendering and pager-style navigation.

## Build

```sh
cargo build --release
```

The single executable is written to:

```sh
target/release/mdview
```

## Use

```sh
target/release/mdview sample.md
```

Keybindings:

- `q` / `Esc`: quit
- `j` / Down: scroll down
- `k` / Up: scroll up
- Space / PageDown: page down
- `b` / PageUp: page up
- `g`: top
- `G`: bottom

Supported Markdown includes headings, emphasis, inline code, fenced code blocks, links, blockquotes, lists, horizontal rules, and tables.

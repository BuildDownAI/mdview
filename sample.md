# mdview

A compact Markdown file viewer for the terminal with **rich text**, *emphasis*,
`inline code`, links to [Rust](https://www.rust-lang.org), and pagination.

## Lists

- Open a file directly.
- Scroll one line at a time.
- Page forward and backward.

1. Ordered items work too.
2. Numbers advance automatically.

> Blockquotes are dimmed and prefixed so they stay readable in a terminal.

## Code

```rust
fn main() {
    println!("hello from mdview");
}
```

## Table

| Key | Action |
| --- | --- |
| q / Esc | Quit |
| j / Down | Scroll down |
| k / Up | Scroll up |
| Space | Page down |
| b | Page up |

---

Resize the terminal and the text will reflow to the new viewport width.

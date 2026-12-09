# Embedding Aeris

`aeris-embed` is a Rust API for applications that want to render web content with the Aeris
engine. It is pre-1.0: the API may change between versions.

## Process model

Page content always runs in a sandboxed renderer process (seccomp and namespaces on Linux;
ADR 0005). The embedder's own executable doubles as the renderer, so call this first in `main`:

```rust
fn main() {
    aeris_embed::run_renderer_if_requested(); // never returns when started as a renderer
    // ... application code ...
}
```

If the sandbox is unavailable, view creation fails with `EmbedError::Renderer`. Content is
never run unsandboxed.

## API

```rust
let engine = aeris_embed::Engine::new()?;        // system fonts, renderer = current exe
let mut view = engine.view(800, 600)?;            // one renderer process per view
view.load_html("<h1>Hi</h1>", "about:blank")?;    // or view.navigate("http://127.0.0.1:8000/")
view.click(10.0, 10.0)?;                          // DOM mousedown/mouseup/click + default actions
view.key("a", "KeyA")?;                           // keydown/keyup to the focused element
let frame = view.frame().unwrap();                // display list, console, title, navigate request
let image = view.render()?;                       // RGBA8, view size
```

- `Frame::navigate` contains a navigation the page requested (a link, a form, `location`).
  The embedder decides whether to follow it, for example with `view.navigate(&url)`.
- `Frame::console` holds page console output. It is page content, so don't log it by default.
- Network: `navigate` and subresources use `aeris-net` with the loopback-only policy (the
  online gate is closed). `file:` documents may load files from their own directory.

## Example

`cargo run -p aeris-embed --example embed -- <out-dir>` loads a page with a script, clicks
a button, and writes `embed-before.png` and `embed-after.png`. It exits non-zero if the click
changed nothing. Acceptance runs it as `embed`.

## Not yet

Scrolling, resizing a loaded view, persistent profiles (cookies and storage are off in
embedded views), and C bindings. Windows/macOS sandboxes are not implemented, so embedding
works on Linux x86_64 only.

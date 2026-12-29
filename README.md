# COSMIC Text Editor
Text editor for the COSMIC desktop

![Screenshot](res/screenshots/screenshot-1.png)

Currently an incomplete **pre-alpha**, this project is a work in progress - issues are expected.

## Testing
This port is built on [GPUI](https://github.com/DM-CA-AI-Agent/gpui). It depends on `cosmic-gpui` and `cosmic-files` by path, so build it from inside a checkout of `cosmic-epoch-gpui`.

You can test by installing a current version of Rust and then building with `cargo`.

```SHELL
git clone --recurse-submodules https://github.com/DM-CA-AI-Agent/cosmic-epoch-gpui
cd cosmic-epoch-gpui/cosmic-edit
cargo build
```

You can get more detailed errors by using the `RUST_LOG` environment variables, that you can invoke for just that one command like this: `RUST_LOG=debug cargo run`. This will give you more detail about the application state. You can go even further with `RUST_LOG=trace cargo run`, that shows all logging details about the application.

## Clippy Lints
PRs are welcome, as it builds a better product for everyone. It is recommended that you check your code with Clippy Lints turned on. You can find more about [Configuring Clippy](https://doc.rust-lang.org/nightly/clippy/configuration.html) here.

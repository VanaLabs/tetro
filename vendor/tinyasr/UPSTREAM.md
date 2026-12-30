TinyASR from https://github.com/dkaraush/tinyasr at c2e03f26442ab2e4b9e14c3919a85eede2f86d84 (Apache 2.0).
The Dev build uses the Rust library. Model weights are separate, pinned in Tetro's fingerprint catalog.
Tetro's changes in src/context.rs, src/file.rs and src/model.rs let an individual file decode exclude digit tokens. src/text.rs recognizes an Armenian full stop when the pack omits its list of sentence endings.
Vana Labs changed src/kernels.rs to compute a nonnegative ARM panel offset in debug builds. The bounds checks and output layout are unchanged.

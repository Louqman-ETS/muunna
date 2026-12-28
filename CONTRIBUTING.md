# Contributing

Bug reports are most useful with a small file that shows the problem. Remove anything private from it first.

- `cargo test -p kimia-core -p kimia-app` runs everywhere, Linux included.
- A new format needs a reader or a writer in `crates/kimia-core/src/doc`, an entry in `format.rs`, and a test.
- New libraries must have a permissive licence (MIT, Apache 2.0, BSD, ISC, Zlib). After adding one, run
  `python3 packaging/notices.py`.
- A conversion never touches the original and never replaces an existing file.

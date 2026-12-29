# Contributing

## Issues

Check for an existing report first. Use `[Area] Short description` for the title,
for example `[Markdown] Image links break when file names contain spaces`.
For bugs, attach a small file that shows the problem. Remove anything private from it first.

Pick the template that fits: *Bug report*, *Idea*, or *New format* for a conversion that is missing.

## Pull requests

Keep each change focused. Use a Conventional Commits title in English, `type(scope): description`.
Use a lowercase component name and a short imperative description.

- `fix(markdown): preserve image links`
- `perf(csv): avoid duplicate formatting`
- `feat(ui): add an export dialog`

Use `Fixes #123` when the change resolves the issue or `Related #123` for partial work.

## Development

- `cargo test -p muunna-core -p muunna-app` runs everywhere, Linux included.
- A new format needs a reader or a writer in `crates/muunna-core/src/doc`, an entry in `format.rs`, and a test.
- New libraries must have a permissive licence (MIT, Apache 2.0, BSD, ISC, Zlib). After adding one, run
  `python3 packaging/notices.py`.
- A conversion never touches the original and never replaces an existing file.

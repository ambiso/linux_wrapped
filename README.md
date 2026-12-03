![WARN: LLM GENERATED](https://img.shields.io/badge/WARN-LLM%20GENERATED-FF6347)

# Linux Wrapped

Linux Wrapped turns saved fish and Zsh history into a short terminal report. See
your top commands, favourite Git and Jujutsu subcommands, most-read man pages,
and a highlight reel of streaks, comebacks and spelling mishaps.

## Run

With Nix, run the GitHub version directly or run from a checkout. Add `--year`
to select a calendar year in your local timezone.

```sh
nix run github:ambiso/linux_wrapped
nix run .
nix run . -- --year 2026
```

From a checkout with Rust and Cargo installed, run `cargo run --locked`. For a
Nix development shell, run `nix develop`.

## History

- **fish** reads `fish_history` under `$XDG_DATA_HOME/fish/`, which defaults to
  `~/.local/share/fish/`. Export `fish_history` to select a named fish session.
- **Zsh** reads `~/.zsh_history` by default. Export `HISTFILE` to use a different
  file. Both plain and extended Zsh history are supported.

The report combines both sources and reflects the entries your shells still
have saved. Time-based highlights and `--year` use timestamped entries. The CLI
reads history locally and prints the report to your terminal. Set `NO_COLOR=1`
to turn off colour.

## Aliases

Pipe the listing from your current shell into Linux Wrapped so it can recognise
aliases for Git, Jujutsu and `man`. Use the command for your shell.

```sh
alias | nix run . -- --fish-aliases -
alias -rL | nix run . -- --zsh-aliases -
```

You can also pass a saved listing as a file, or supply both shells' listings
with the two options. Linux Wrapped parses literal commands and fixed arguments
as text. It never evaluates alias bodies or loads shell configuration. Top
commands are counted as typed.

## AI assistance

Most of the current code and this README were written with AI assistance. The
original CLI predates these changes. AI assistance was used to add fish support,
extend Zsh support, add alias handling, package the CLI with Nix and expand the
report and tests.

## Licence

Linux Wrapped is licensed under the [EUPL-1.2](LICENSE).

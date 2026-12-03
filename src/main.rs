mod agents;
mod aliases;
mod history;
mod reports;

use std::{
    borrow::Cow,
    collections::HashMap,
    env, fmt,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::ExitCode,
};

use shlex::bytes::Shlex;
use terminal_size::{terminal_size_of, Height, Width};
use time::{OffsetDateTime, UtcOffset};
use unicode_width::UnicodeWidthStr;

use {aliases::Aliases, history::Entry};

#[derive(Clone, Copy)]
enum Vcs {
    Git,
    Jj,
}

#[derive(Default)]
struct State {
    man_pages: HashMap<String, u32>,
    git_subcommands: HashMap<String, u32>,
    jj_subcommands: HashMap<String, u32>,
    commands: HashMap<String, u32>,
    typed_commands: HashMap<String, u32>,
    events: Vec<reports::Event>,
    agent_usage: agents::Usage,
}

fn vcs_subcommand(vcs: Vcs, args: &mut impl Iterator<Item = Vec<u8>>) -> Option<Vec<u8>> {
    while let Some(mut arg) = args.next() {
        let mut option = arg.splitn(2, |&byte| byte == b'=');
        let name = option.next().unwrap();
        let has_value = option.next().is_some();
        match (vcs, name) {
            (
                Vcs::Git,
                b"-C" | b"-c" | b"--git-dir" | b"--work-tree" | b"--namespace" | b"--config-env"
                | b"--attr-source" | b"--shallow-file",
            )
            | (
                Vcs::Jj,
                b"-R" | b"--repository" | b"--at-operation" | b"--at-op" | b"--color" | b"--config"
                | b"--config-file" | b"--config-toml",
            ) => {
                if !has_value {
                    args.next()?;
                }
            }
            (Vcs::Git, b"--exec-path") if has_value => {}
            (
                Vcs::Git,
                b"-p"
                | b"-P"
                | b"--paginate"
                | b"--no-pager"
                | b"--no-replace-objects"
                | b"--no-lazy-fetch"
                | b"--no-optional-locks"
                | b"--no-advice"
                | b"--bare"
                | b"--literal-pathspecs"
                | b"--no-literal-pathspecs"
                | b"--glob-pathspecs"
                | b"--noglob-pathspecs"
                | b"--icase-pathspecs",
            )
            | (
                Vcs::Jj,
                b"--ignore-working-copy"
                | b"--no-integrate-operation"
                | b"--ignore-immutable"
                | b"--debug"
                | b"--quiet"
                | b"--no-pager"
                | [b'-', b'R', _, ..],
            ) => {}
            (_, [first, ..]) if first.is_ascii_alphanumeric() => {
                // Shell operators can be attached directly to the subcommand.
                if let Some(end) = arg.iter().position(|byte| b";&|<>".contains(byte)) {
                    arg.truncate(end);
                }
                return Some(arg);
            }
            _ => return None,
        }
    }
    None
}

fn count_word(counts: &mut HashMap<String, u32>, word: &[u8]) {
    if let Ok(word) = std::str::from_utf8(word) {
        *counts.entry(word.to_owned()).or_default() += 1;
    }
}

fn local_time(seconds: i64) -> Option<OffsetDateTime> {
    let time = OffsetDateTime::from_unix_timestamp(seconds).ok()?;
    time.checked_to_offset(UtcOffset::local_offset_at(time).unwrap_or(UtcOffset::UTC))
}

fn man_page(args: &mut impl Iterator<Item = Vec<u8>>) -> Option<String> {
    let mut page = args.next()?;
    if page == b"--" {
        page = args.next()?;
    }
    let section_digits = page.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if section_digits > 0 && section_digits == page.len() {
        page = args.next()?;
    } else if section_digits > 0
        && section_digits + 1 == page.len()
        && page[section_digits].is_ascii_alphabetic()
    {
        if let Some(topic) = args.next() {
            page = topic;
        }
    }
    String::from_utf8(page)
        .ok()
        .filter(|page| !page.is_empty() && !page.starts_with('-'))
}

fn process_command_history(
    state: &mut State,
    command_history: impl Iterator<Item = Entry>,
    year: Option<i32>,
    aliases: &Aliases,
) {
    for entry in command_history {
        let time = entry.timestamp.and_then(local_time);
        if year.is_some_and(|year| time.map(|time| time.year()) != Some(year)) {
            continue;
        }
        let first_line = entry.command.split(|&byte| byte == b'\n').next().unwrap();
        let mut words = Shlex::new(first_line);
        // Skip leading environment assignments before identifying the command.
        let Some(command) = words.find(|word| !word.is_empty() && !word.contains(&b'=')) else {
            continue;
        };
        let Ok(command) = String::from_utf8(command) else {
            continue;
        };
        let known_alias = aliases.contains(&command);
        let resolved = aliases.resolve(&command);
        let categorize = resolved.is_some() || !known_alias;
        let (target, prefix) = resolved.unwrap_or((command.as_str(), Vec::new()));
        *state.commands.entry(target.to_owned()).or_default() += 1;
        *state.typed_commands.entry(command.clone()).or_default() += 1;

        let launch =
            agents::Launch::from_command(target).or_else(|| agents::Launch::from_command(&command));
        let mut signature = DefaultHasher::new();
        let mut agent_args = Vec::new();
        let mut manual = None;
        let vcs = {
            let mut args = prefix
                .into_iter()
                .chain(words.inspect(|word| word.hash(&mut signature)))
                .inspect(|word| {
                    if launch.is_some() {
                        agent_args.push(word.clone());
                    }
                });
            let vcs = match if categorize { target } else { "" } {
                "man" => {
                    manual = man_page(&mut args);
                    if let Some(page) = &manual {
                        *state.man_pages.entry(page.clone()).or_default() += 1;
                    }
                    None
                }
                "git" => {
                    if let Some(subcommand) = vcs_subcommand(Vcs::Git, &mut args) {
                        count_word(&mut state.git_subcommands, &subcommand);
                    }
                    Some(Vcs::Git)
                }
                "jj" => {
                    if let Some(subcommand) = vcs_subcommand(Vcs::Jj, &mut args) {
                        count_word(&mut state.jj_subcommands, &subcommand);
                    }
                    Some(Vcs::Jj)
                }
                _ => None,
            };
            if time.is_some() || launch.is_some() {
                args.for_each(drop);
            }
            vcs
        };

        if let Some(launch) = launch {
            state.agent_usage.record(launch, &agent_args);
        }
        if let Some(time) = time {
            state.events.push(reports::Event {
                time,
                command,
                man_page: manual,
                vcs,
                arguments: signature.finish(),
                known_alias,
            });
        }
    }
}

fn ranked(counts: &HashMap<String, u32>, limit: usize) -> impl Iterator<Item = String> + '_ {
    let mut ranked: Vec<_> = counts.iter().map(|(name, count)| (count, name)).collect();
    ranked.sort_unstable();
    ranked
        .into_iter()
        .rev()
        .take(limit)
        .map(|(count, name)| format!("{} ×{count}", name.escape_debug()))
}

struct Style {
    color: bool,
    columns: usize,
    rows_left: usize,
}

impl Style {
    fn for_stdout() -> Self {
        let (Width(columns), Height(rows)) =
            terminal_size_of(io::stdout()).unwrap_or((Width(80), Height(24)));
        Self {
            color: io::stdout().is_terminal()
                && env::var_os("TERM").is_none_or(|value| value != "dumb")
                && env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()),
            columns: usize::from(columns).saturating_sub(1).max(1),
            // Leave room for the shell prompt after the report.
            rows_left: usize::from(rows).saturating_sub(2).max(1),
        }
    }

    fn heading(&mut self, text: &str) {
        self.line(text, "", "\x1b[1;36m");
    }

    fn award(&mut self, title: &str, text: fmt::Arguments<'_>) {
        self.line(title, &format!("  {text}"), "\x1b[1;33m");
    }

    fn note(&mut self, text: &str) {
        self.line("", &format!("  {text}"), "");
    }

    fn ranking(&mut self, title: &str, items: impl Iterator<Item = String>, rows: usize) {
        self.items(title, items, "\x1b[1;36m", rows);
    }

    fn award_items(&mut self, title: &str, items: impl Iterator<Item = String>) {
        let rows = if self.rows_left >= 6 { 2 } else { 1 };
        self.items(title, items, "\x1b[1;33m", rows);
    }

    fn items(
        &mut self,
        title: &str,
        items: impl Iterator<Item = String>,
        color: &str,
        mut rows: usize,
    ) {
        let mut label = title;
        let mut body = String::new();
        for item in items {
            if !body.is_empty()
                && label.width() + body.width() + ", ".len() + item.width() > self.columns
            {
                self.line(label, &body, color);
                rows -= 1;
                if rows == 0 || self.rows_left == 0 {
                    return;
                }
                label = "";
                body.clear();
            }
            let separator = if body.is_empty() { "  " } else { ", " };
            body.push_str(separator);
            body.push_str(&item);
        }
        if !body.is_empty() {
            self.line(label, &body, color);
        }
    }

    fn line(&mut self, heading: &str, rest: &str, color: &str) {
        if self.rows_left == 0 {
            return;
        }
        self.rows_left -= 1;
        let heading = clip(heading, self.columns);
        let rest = clip(rest, self.columns - heading.width());
        if self.color && !heading.is_empty() {
            println!("{color}{heading}\x1b[0m{rest}");
        } else {
            println!("{heading}{rest}");
        }
    }
}

fn clip(text: &str, columns: usize) -> Cow<'_, str> {
    if columns == 0 {
        return Cow::Borrowed("");
    }
    if text.width() <= columns {
        return Cow::Borrowed(text);
    }
    for (offset, ch) in text.char_indices() {
        if text[..offset + ch.len_utf8()].width() >= columns {
            return Cow::Owned(format!("{}…", &text[..offset]));
        }
    }
    Cow::Borrowed(text)
}

const USAGE: &str = "Usage: linux_wrapped [--year YEAR] [--fish-aliases FILE] [--zsh-aliases FILE]\n\nSummarize saved fish and Zsh history. --year uses the local calendar and includes only timestamped entries.\nHISTFILE selects a Zsh history file. An exported fish_history selects a fish session.\nAlias listings come from fish `alias` or Zsh `alias -rL`. Use - to read a listing from standard input.";

fn main() -> ExitCode {
    if let Err(message) = run() {
        eprintln!("{message}\n\n{USAGE}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let mut year = None;
    let mut fish_aliases = None;
    let mut zsh_aliases = None;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("--year") => {
                year = args.next().and_then(|year| year.to_str()?.parse().ok());
                if year.is_none_or(|year| !(1..=9999).contains(&year)) {
                    return Err("YEAR must be between 1 and 9999.".to_owned());
                }
            }
            Some("--fish-aliases" | "--zsh-aliases") => {
                let path = args
                    .next()
                    .filter(|path| !path.is_empty() && !path.to_string_lossy().starts_with("--"))
                    .ok_or_else(|| format!("{} requires a file or -.", flag.to_string_lossy()))?;
                if flag == "--fish-aliases" {
                    fish_aliases = Some(PathBuf::from(path));
                } else {
                    zsh_aliases = Some(PathBuf::from(path));
                }
            }
            _ => return Err(format!("Unexpected argument {}.", flag.to_string_lossy())),
        }
    }
    if fish_aliases.as_deref() == Some(Path::new("-"))
        && zsh_aliases.as_deref() == Some(Path::new("-"))
    {
        return Err("Only one alias listing can use standard input.".to_owned());
    }

    let read_aliases = |path: Option<PathBuf>, defaults: fn() -> Aliases| match path {
        Some(path) => Aliases::read(&path)
            .map_err(|error| format!("Could not read alias listing {} ({error}).", path.display())),
        None => Ok(defaults()),
    };
    print_report(
        year,
        &read_aliases(fish_aliases, Aliases::from_fish_config)?,
        &read_aliases(zsh_aliases, Aliases::from_zsh_config)?,
    );
    Ok(())
}

fn print_report(year: Option<i32>, fish_aliases: &Aliases, zsh_aliases: &Aliases) {
    let mut state = State::default();
    if let Some(history) = history::zsh() {
        process_command_history(&mut state, history, year, zsh_aliases);
    }
    if let Some(history) = history::fish() {
        process_command_history(&mut state, history, year, fish_aliases);
    }
    if state.commands.is_empty() {
        if let Some(year) = year {
            println!("No timestamped history entries found for {year}.");
        } else {
            println!("No saved history entries found.");
        }
        return;
    }
    let mut style = Style::for_stdout();
    let detailed_rankings = style.rows_left >= 32;
    let scope = year.map_or_else(|| "All dates".to_owned(), |year| format!("{year} edition"));
    let entries: u64 = state.commands.values().map(|&count| u64::from(count)).sum();
    let commands = state.commands.len();
    let summary = format!(
        "{scope}, {entries} saved {}, {commands} distinct {}",
        if entries == 1 { "entry" } else { "entries" },
        if commands == 1 { "command" } else { "commands" }
    );
    style.heading("LINUX WRAPPED");
    style.line("", &summary, "");
    if style.rows_left >= 14 {
        style.heading("");
    }

    let command_rows = if detailed_rankings { 4 } else { 1 };
    let vcs_rows = if detailed_rankings { 2 } else { 1 };
    style.ranking("Top commands", ranked(&state.commands, 15), command_rows);
    if style.rows_left >= 8 {
        let sponsor = "Maybe consider sponsoring them?";
        let repeat = state
            .commands
            .iter()
            .max_by_key(|&(name, count)| (count, name));
        let note = repeat
            .filter(|&(_, &count)| count > 1)
            .map(|(name, count)| {
                format!("\"{}\" again? {count} runs. {sponsor}", name.escape_debug())
            });
        style.note(
            note.as_deref()
                .filter(|text| text.width() + 2 <= style.columns)
                .unwrap_or(sponsor),
        );
    }
    style.ranking("Git", ranked(&state.git_subcommands, 5), vcs_rows);
    style.ranking("jj", ranked(&state.jj_subcommands, 5), vcs_rows);

    let lookups: u64 = state
        .man_pages
        .values()
        .map(|&count| u64::from(count))
        .sum();
    if lookups > 0 {
        style.ranking(
            "Man pages",
            std::iter::once(format!("{lookups} opened")).chain(ranked(&state.man_pages, 2)),
            1,
        );
    }

    reports::print(
        &mut style,
        &state.commands,
        &state.typed_commands,
        &mut state.events,
        &state.agent_usage,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipping_reserves_a_column_for_the_ellipsis() {
        assert_eq!(clip("工具abcd", 5), "工具…");
        assert_eq!(clip("abcdef", 1), "…");
        assert_eq!(clip("工具", 4), "工具");
        assert_eq!(clip("abcdef", 0), "");
    }

    fn untimed(command: &[u8]) -> Entry {
        Entry {
            command: command.to_vec(),
            timestamp: None,
        }
    }

    #[test]
    fn fish_multiline_entries_count_the_first_command() {
        let mut state = State::default();
        let entries = [b"git\nstatus".as_slice(), b"man\t 2\topen"];
        process_command_history(
            &mut state,
            entries.into_iter().map(untimed),
            None,
            &Aliases::default(),
        );

        assert_eq!(state.commands.get("git"), Some(&1));
        assert!(state.git_subcommands.is_empty());
        assert_eq!(state.man_pages.get("open"), Some(&1));
    }

    #[test]
    fn jj_counts_explicit_subcommands_after_global_options() {
        let entries = [
            "jj log",
            "JJ_CONFIG='my config.toml' jj --no-pager -R 'my repo' --color=never log",
            "jj -R./repo --at-op=@ st",
            "jj --config 'user.name=Jane Doe' git fetch",
            "jj status; echo done",
            "jj --version",
            "jj --config-file file.toml",
            "jj | less",
            "jj",
            "git log",
        ];
        let mut state = State::default();
        let history = entries.into_iter().map(|entry| untimed(entry.as_bytes()));
        process_command_history(&mut state, history, None, &Aliases::default());

        assert_eq!(state.commands.get("jj"), Some(&9));
        assert_eq!(state.git_subcommands.get("log"), Some(&1));
        assert_eq!(
            state.jj_subcommands,
            HashMap::from([
                ("log".to_owned(), 2),
                ("st".to_owned(), 1),
                ("git".to_owned(), 1),
                ("status".to_owned(), 1),
            ])
        );
    }

    #[test]
    fn git_options_do_not_get_counted_as_subcommands() {
        let entries = [
            "git -C '/tmp/my repo' -c core.pager=cat status",
            "g --git-dir=.git --no-pager status",
            "git --version",
            "git --exec-path",
            "git --exec-path=/somewhere log",
            "gca -m 'a commit'",
        ];
        let mut state = State::default();
        process_command_history(
            &mut state,
            entries.into_iter().map(|entry| untimed(entry.as_bytes())),
            None,
            &Aliases::default(),
        );
        assert_eq!(
            state.git_subcommands,
            HashMap::from([
                ("status".to_owned(), 2),
                ("log".to_owned(), 1),
                ("commit".to_owned(), 1),
            ])
        );
        assert_eq!(state.commands, HashMap::from([("git".to_owned(), 6)]));
    }

    #[test]
    fn alias_arguments_feed_categories_and_top_commands_group_targets() {
        let aliases = Aliases::parse(
            br#"alias gs='g status'
alias g='git -C "my repo"'
alias jlog 'jj --no-pager log'
alias manual='man 1'
alias ga='echo test | cat'
"#
            .as_slice(),
        )
        .unwrap();
        let entries = [b"gs".as_slice(), b"g log", b"jlog", b"manual git", b"ga"];
        let mut state = State::default();
        process_command_history(&mut state, entries.into_iter().map(untimed), None, &aliases);

        assert_eq!(
            state.git_subcommands,
            HashMap::from([("status".to_owned(), 1), ("log".to_owned(), 1)])
        );
        assert_eq!(state.jj_subcommands, HashMap::from([("log".to_owned(), 1)]));
        assert_eq!(state.man_pages, HashMap::from([("git".to_owned(), 1)]));
        assert_eq!(
            state.commands,
            HashMap::from([
                ("git".to_owned(), 2),
                ("jj".to_owned(), 1),
                ("man".to_owned(), 1),
                ("ga".to_owned(), 1),
            ])
        );
        assert_eq!(state.typed_commands.get("gs"), Some(&1));
    }
}

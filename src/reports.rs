use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
};

use time::{Month, OffsetDateTime};
use unicode_width::UnicodeWidthStr;

use crate::{agents::Usage, Style, Vcs};

pub struct Event {
    pub time: OffsetDateTime,
    pub command: String,
    pub man_page: Option<String>,
    pub vcs: Option<Vcs>,
    pub arguments: u64,
    pub known_alias: bool,
}

#[derive(Default)]
struct Highlights<'a> {
    prime_time: Option<(usize, u8, u32)>,
    streak: u32,
    comeback: Option<(i64, &'a str)>,
    jj_month: Option<(i32, Month, u32, u32)>,
    manual_follow_up: Option<(&'a str, u32)>,
    typos: Vec<((&'a str, &'a str), u32)>,
    repeat_run: Option<(&'a str, u32)>,
    repeat_pair: Option<((&'a str, &'a str), u32)>,
}

pub fn print(
    style: &mut Style,
    commands: &HashMap<String, u32>,
    typed_commands: &HashMap<String, u32>,
    events: &mut [Event],
    agent_usage: &Usage,
) {
    let deep_cuts = commands.values().filter(|&&count| count == 1).count();
    let coding_agents = agent_usage.summary();
    if style.rows_left < 2 || (deep_cuts == 0 && events.is_empty() && coding_agents.is_empty()) {
        return;
    }
    let highlights = summarize(typed_commands, events);
    if style.rows_left >= 9 {
        style.heading("");
    }
    style.heading("The highlight reel");
    if !coding_agents.is_empty() {
        let title = "Vibe check";
        let joke = ". The robots want credit.";
        let joke = if title.width() + 2 + coding_agents.width() + joke.width() <= style.columns {
            joke
        } else {
            ""
        };
        style.award(title, format_args!("{coding_agents}{joke}"));
        if agent_usage.vibe_yolo > 0 {
            style.note(&format!(
                "Mistral Vibe --yolo ×{}. Permission slips are optional, apparently.",
                agent_usage.vibe_yolo
            ));
        }
        if agent_usage.claude_skip_permissions > 0 {
            style.note(&format!(
                "Claude --dangerously-skip-permissions ×{}. What could go wrong?",
                agent_usage.claude_skip_permissions
            ));
        }
    }
    if let Some((weekday, hour, count)) = highlights.prime_time {
        let day = [
            "Mondays",
            "Tuesdays",
            "Wednesdays",
            "Thursdays",
            "Fridays",
            "Saturdays",
            "Sundays",
        ][weekday];
        style.award(
            "Busiest hour",
            format_args!(
                "{day} {hour:02}:00 to {hour:02}:59 local time, {count} saved {}.",
                if count == 1 { "command" } else { "commands" }
            ),
        );
        style.award(
            "Longest streak",
            format_args!(
                "{} {} straight. Touch grass?",
                highlights.streak,
                if highlights.streak == 1 {
                    "day"
                } else {
                    "days"
                }
            ),
        );
    }
    let typo_candidates: Vec<_> = highlights
        .typos
        .into_iter()
        .map(|((typed, corrected), matches)| {
            (
                typed,
                corrected,
                typed_commands.get(typed).copied().unwrap_or(matches),
            )
        })
        .collect();
    if !typo_candidates.is_empty() {
        let notes: Vec<_> = typo_candidates
            .iter()
            .enumerate()
            .map(|(index, &(typed, corrected, count))| {
                let typed = typed.escape_debug();
                let corrected = corrected.escape_debug();
                let frequency = if count == 1 {
                    "once".to_owned()
                } else {
                    format!("{count} times")
                };
                match index {
                    0 => format!(
                        "And you used \"{typed}\" {frequency}. Or did you mean \"{corrected}\"?"
                    ),
                    1 => format!(
                        "\"{corrected}\" was right there. You went with \"{typed}\" {frequency}."
                    ),
                    _ => format!("\"{typed}\" {frequency}? Bold choice. \"{corrected}\" says hi."),
                }
            })
            .collect();
        if style.rows_left >= notes.len() + 5
            && notes.iter().all(|note| note.width() + 2 <= style.columns)
        {
            style.heading("Spelling bee");
            for note in notes {
                style.note(&note);
            }
        } else {
            style.award_items(
                "Spelling bee",
                typo_candidates
                    .into_iter()
                    .map(|(typed, corrected, count)| {
                        format!(
                            "{} ×{count} → {}",
                            typed.escape_debug(),
                            corrected.escape_debug()
                        )
                    }),
            );
        }
    }
    if deep_cuts > 0 {
        style.award(
            "Deep cuts",
            format_args!(
                "{deep_cuts} {} got one outing. The reunion tour can wait.",
                if deep_cuts == 1 {
                    "command"
                } else {
                    "commands"
                }
            ),
        );
    }
    if let Some((gap, command)) = highlights.comeback {
        style.award(
            "Comeback tour",
            format_args!(
                "\"{}\" returned after {gap} {}. It says it was busy.",
                command.escape_debug(),
                if gap == 1 { "day" } else { "days" }
            ),
        );
    }
    if let Some((year, month, jj, git)) = highlights.jj_month {
        style.award(
            "Your Jujutsu era",
            format_args!("{month} {year} (jj {jj}, Git {git}). Git had a good run."),
        );
    }
    if let Some((page, count)) = highlights.manual_follow_up {
        style.award(
            "RTFM redemption",
            format_args!(
                "{} ×{count} within 10 min of the man page. Studying paid off.",
                page.escape_debug()
            ),
        );
    }
    if let Some((command, count)) = highlights.repeat_run {
        style.award(
            "On repeat",
            format_args!(
                "\"{}\" {count} times in a row. It heard you the first time.",
                command.escape_debug()
            ),
        );
    }
    if let Some(((first, second), count)) = highlights.repeat_pair {
        style.award(
            "On cue",
            format_args!(
                "\"{}\" then \"{}\", {count} times. You rehearsed this.",
                first.escape_debug(),
                second.escape_debug()
            ),
        );
    }
}

fn summarize<'a>(commands: &HashMap<String, u32>, events: &'a mut [Event]) -> Highlights<'a> {
    events.sort_by_key(|event| event.time);
    let mut result = Highlights::default();
    let mut hours = [[0; 24]; 7];
    let mut dates = BTreeSet::new();
    let mut last_seen = HashMap::new();
    let mut months = BTreeMap::<_, (u32, u32)>::new();
    let mut pending_manuals = HashMap::<_, OffsetDateTime>::new();
    let mut manual_counts = HashMap::new();

    for event in events.iter() {
        let date = event.time.date();
        let name = event.command.as_str();
        let weekday = event.time.weekday().number_days_from_monday() as usize;
        hours[weekday][event.time.hour() as usize] += 1;
        dates.insert(date);

        if let Some(previous) = last_seen.insert(name, date) {
            let gap = (date - previous).whole_days();
            if gap > 0
                && result
                    .comeback
                    .is_none_or(|(best, cmd)| (gap, Reverse(name)) > (best, Reverse(cmd)))
            {
                result.comeback = Some((gap, name));
            }
        }

        if let Some(vcs) = event.vcs {
            let (git, jj) = months.entry((date.year(), date.month() as u8)).or_default();
            match vcs {
                Vcs::Git => *git += 1,
                Vcs::Jj => *jj += 1,
            }
        }

        if let Some(&read_at) = pending_manuals.get(name) {
            let seconds = (event.time - read_at).whole_seconds();
            if (1..=600).contains(&seconds) {
                *manual_counts.entry(name).or_default() += 1;
                pending_manuals.remove(name);
            }
        }
        if let Some(page) = event.man_page.as_deref() {
            pending_manuals.insert(page, event.time);
        }
    }

    result.prime_time = hours
        .into_iter()
        .enumerate()
        .flat_map(|(day, hours)| {
            hours
                .into_iter()
                .enumerate()
                .map(move |(hour, count)| (day, hour as u8, count))
        })
        .filter(|&(_, _, count)| count > 0)
        .max_by_key(|&(day, hour, count)| (count, Reverse((day, hour))));

    let mut current = 0;
    let mut previous = None;
    for date in dates {
        current = if previous.is_some() && date.previous_day() == previous {
            current + 1
        } else {
            1
        };
        result.streak = result.streak.max(current);
        previous = Some(date);
    }

    let mut saw_git = false;
    for ((year, month), (git, jj)) in months {
        saw_git |= git > 0;
        if saw_git && jj > git {
            result.jj_month = Some((year, Month::try_from(month).unwrap(), jj, git));
            break;
        }
    }
    result.manual_follow_up = manual_counts
        .into_iter()
        .max_by_key(|&(name, count)| (count, Reverse(name)));

    let mut typo_counts = HashMap::new();
    let mut pair_counts = HashMap::new();
    let mut repeat_run = 1;
    for pair in events.windows(2) {
        let (before, after) = (&pair[0], &pair[1]);
        let seconds = (after.time - before.time).whole_seconds();
        let names = (before.command.as_str(), after.command.as_str());
        let close_together = seconds <= 5 * 60;

        // A long gap starts a new run, even if the commands are adjacent in saved history.
        if close_together && names.0 == names.1 {
            repeat_run += 1;
            if repeat_run >= 3 && result.repeat_run.is_none_or(|(_, best)| repeat_run > best) {
                result.repeat_run = Some((names.0, repeat_run));
            }
        } else {
            repeat_run = 1;
            if close_together {
                *pair_counts.entry(names).or_default() += 1;
            }
        }

        if seconds <= 30 && !before.known_alias && before.arguments == after.arguments {
            let more_common = commands.get(names.1) > commands.get(names.0);
            if resembles_typo(names.0, names.1, more_common) {
                *typo_counts.entry(names).or_default() += 1;
            }
        }
    }
    result.typos = rank_typos(typo_counts);
    result.repeat_pair = pair_counts
        .into_iter()
        .filter(|&(names, count)| {
            count >= 3 && !result.typos.iter().any(|&(typo, _)| typo == names)
        })
        .max_by_key(|&(names, count)| (count, Reverse(names)));
    result
}

fn rank_typos<'a>(candidates: HashMap<(&'a str, &'a str), u32>) -> Vec<((&'a str, &'a str), u32)> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let nix_names =
        option_env!("LINUX_WRAPPED_NIX_PACKAGES").and_then(|path| fs::read_to_string(path).ok());
    let nix_names: HashSet<_> = nix_names
        .as_deref()
        .into_iter()
        .flat_map(str::lines)
        .collect();
    let path: Vec<PathBuf> = env::var_os("PATH")
        .iter()
        .flat_map(env::split_paths)
        .collect();
    let mut ranked: Vec<_> = candidates.into_iter().collect();
    ranked.sort_unstable_by_key(|&(names, count)| (Reverse(count), names));
    let mut seen = HashSet::new();
    ranked
        .into_iter()
        .filter(|&((typed, _), _)| {
            seen.insert(typed)
                && !nix_names.contains(typed)
                && !path.iter().any(|dir| is_executable(&dir.join(typed)))
        })
        .take(3)
        .collect()
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
        }
        #[cfg(not(unix))]
        {
            metadata.is_file()
        }
    })
}

fn resembles_typo(typed: &str, corrected: &str, more_common: bool) -> bool {
    // Short, valid commands are often only one letter apart.
    let (typed, corrected) = (typed.as_bytes(), corrected.as_bytes());
    let command_byte = |byte: &u8| byte.is_ascii_alphanumeric() || b"._+-".contains(byte);
    if typed.len().min(corrected.len()) < 3
        || !typed.iter().chain(corrected).all(command_byte)
        || typed == corrected
    {
        return false;
    }
    let (shorter, longer) = if typed.len() <= corrected.len() {
        (typed, corrected)
    } else {
        (corrected, typed)
    };
    let common = shorter
        .iter()
        .zip(longer)
        .take_while(|(a, b)| a == b)
        .count();
    let (left, right) = (&shorter[common..], &longer[common..]);
    match (left, right) {
        ([a, b, rest_left @ ..], [c, d, rest_right @ ..])
            if a == d && b == c && rest_left == rest_right =>
        {
            true
        }
        ([_, rest_left @ ..], [_, rest_right @ ..]) if shorter.len() == longer.len() => {
            more_common && rest_left == rest_right
        }
        (left, [_, rest @ ..]) if longer.len() == shorter.len() + 1 => more_common && left == rest,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Date;

    #[test]
    fn highlights_use_calendar_dates_and_order_entries_from_both_shells() {
        let event = |month, day, minute, second, command: &str| Event {
            time: Date::from_calendar_date(2025, month, day)
                .unwrap()
                .with_hms(23, minute, second)
                .unwrap()
                .assume_utc(),
            command: command.to_owned(),
            man_page: None,
            vcs: None,
            arguments: 0,
            known_alias: false,
        };
        let mut events = [
            event(Month::February, 3, 0, 0, "jj"),
            event(Month::January, 7, 0, 25, "curl"),
            event(Month::January, 6, 10, 0, "rsync"),
            event(Month::January, 6, 20, 0, "git"),
            event(Month::January, 7, 0, 0, "culr"),
            event(Month::January, 6, 0, 0, "man"),
            event(Month::February, 3, 15, 0, "rsync"),
            event(Month::January, 7, 10, 0, "curll"),
            event(Month::January, 7, 10, 31, "curl"),
        ];
        events[0].vcs = Some(Vcs::Jj);
        events[3].vcs = Some(Vcs::Git);
        events[5].man_page = Some("rsync".to_owned());
        let counts = HashMap::from([("curl".to_owned(), 2), ("curll".to_owned(), 1)]);
        let highlights = summarize(&counts, &mut events);

        assert_eq!(highlights.prime_time, Some((0, 23, 5)));
        assert_eq!(highlights.streak, 2);
        assert_eq!(highlights.comeback, Some((28, "rsync")));
        assert_eq!(highlights.jj_month, Some((2025, Month::February, 1, 0)));
        assert_eq!(highlights.manual_follow_up, Some(("rsync", 1)));
        assert_eq!(highlights.typos, vec![(("culr", "curl"), 1)]);
    }

    #[test]
    fn recurring_commands_and_pairs_need_three_occurrences_with_short_gaps() {
        let mut events: Vec<_> = [
            (100, "git"),
            (110, "git"),
            (120, "git"),
            (421, "git"),
            (440, "ls"),
            (450, "pwd"),
            (460, "ls"),
            (470, "pwd"),
            (480, "ls"),
            (490, "pwd"),
            (800, "ls"),
            (1101, "pwd"),
        ]
        .into_iter()
        .map(|(timestamp, command)| Event {
            time: OffsetDateTime::from_unix_timestamp(timestamp).unwrap(),
            command: command.to_owned(),
            man_page: None,
            vcs: None,
            arguments: 0,
            known_alias: false,
        })
        .collect();
        let highlights = summarize(&HashMap::new(), &mut events);

        assert_eq!(highlights.repeat_run, Some(("git", 3)));
        assert_eq!(highlights.repeat_pair, Some((("ls", "pwd"), 3)));
    }

    #[test]
    fn typo_requires_one_edit_and_a_more_common_target_unless_letters_swapped() {
        assert!(resembles_typo("culr", "curl", false));
        assert!(resembles_typo("curll", "curl", true));
        assert!(resembles_typo("curl", "curll", true));
        assert!(resembles_typo("cirl", "curl", true));
        assert!(!resembles_typo("cat", "bat", false));
        assert!(!resembles_typo("curl", "curl", true));
        assert!(!resembles_typo("ls", "sl", true));
        assert!(!resembles_typo("cuurl", "cutl", true));
    }
}

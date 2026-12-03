use std::{
    env, fs,
    io::{self, BufRead, BufReader},
    path::PathBuf,
};

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub command: Vec<u8>,
    pub timestamp: Option<i64>,
}

pub fn zsh() -> Option<impl Iterator<Item = Entry>> {
    let path = match env::var_os("HISTFILE") {
        Some(path) if path.is_empty() => return None,
        Some(path) => PathBuf::from(path),
        None => home::home_dir()?.join(".zsh_history"),
    };
    Some(zsh_entries(read_lines(path)?))
}

pub fn fish() -> Option<impl Iterator<Item = Entry>> {
    let session = match env::var("fish_history") {
        Ok(name) if name.is_empty() => return None,
        Ok(name) if name.chars().all(|c| c.is_alphanumeric() || c == '_') => name,
        _ => String::from("fish"),
    };
    let data_dir = match env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => home::home_dir()?.join(".local/share"),
    };
    let path = data_dir.join("fish").join(format!("{session}_history"));
    Some(fish_entries(read_lines(path)?))
}

fn read_lines(path: PathBuf) -> Option<impl Iterator<Item = Vec<u8>>> {
    let file = match fs::metadata(&path).and_then(|info| {
        if info.is_file() {
            fs::File::open(&path)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a regular file",
            ))
        }
    }) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            eprintln!("Could not open {} ({error})", path.display());
            return None;
        }
    };

    Some(
        BufReader::new(file)
            .split(b'\n')
            .map_while(move |line| match line {
                Ok(line) => Some(line),
                Err(error) => {
                    eprintln!("Could not finish reading {} ({error})", path.display());
                    None
                }
            })
            .fuse(),
    )
}

fn zsh_entries(mut lines: impl Iterator<Item = Vec<u8>>) -> impl Iterator<Item = Entry> {
    std::iter::from_fn(move || {
        let mut command = lines.next()?;
        // Zsh appends a backslash to each physical line that continues an entry.
        while command.ends_with(b"\\") {
            let Some(line) = lines.next() else { break };
            command.pop();
            command.push(b'\n');
            command.extend(line);
        }

        if let Some((timestamp, text)) = zsh_timestamp(&command) {
            command.drain(..command.len() - text.len());
            Some(Entry {
                command,
                timestamp: Some(timestamp),
            })
        } else {
            Some(Entry {
                command,
                timestamp: None,
            })
        }
    })
}

fn zsh_timestamp(line: &[u8]) -> Option<(i64, &[u8])> {
    let mut fields = line.strip_prefix(b": ")?.splitn(2, |&byte| byte == b';');
    let mut times = fields.next()?.splitn(2, |&byte| byte == b':');
    let timestamp = parse_seconds(times.next()?)?;
    parse_seconds(times.next()?)?; // Zsh stores elapsed seconds after the start time.
    Some((timestamp, fields.next()?))
}

fn fish_entries(lines: impl Iterator<Item = Vec<u8>>) -> impl Iterator<Item = Entry> {
    let mut lines = lines.peekable();
    std::iter::from_fn(move || {
        let command = lines.find_map(|line| parse_fish_command(&line))?;
        let mut timestamp = None;
        while let Some(line) = lines.next_if(|line| !line.starts_with(b"- cmd: ")) {
            if let Some(value) = line.strip_prefix(b"  when: ") {
                timestamp = parse_seconds(value);
            }
        }
        Some(Entry { command, timestamp })
    })
}

fn parse_seconds(value: &[u8]) -> Option<i64> {
    std::str::from_utf8(value).ok()?.trim().parse().ok()
}

fn parse_fish_command(line: &[u8]) -> Option<Vec<u8>> {
    // Fish stores each command on a single line, escaping backslashes and newlines.
    let encoded = line.strip_prefix(b"- cmd: ")?;
    let mut bytes = encoded.iter().copied().peekable();
    let mut command = Vec::with_capacity(encoded.len());
    while let Some(byte) = bytes.next() {
        command.push(match byte {
            b'\\' if bytes.next_if_eq(&b'\\').is_some() => b'\\',
            b'\\' if bytes.next_if_eq(&b'n').is_some() => b'\n',
            _ => byte,
        });
    }
    Some(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fish_decodes_escapes_and_associates_timestamps_with_their_own_entry() {
        let input = br"- cmd: printf '%s\\n' a: # b\ngit status
  when: 123
  paths:
    - /tmp/example
- cmd: jj log
- cmd: pwd
  when: 456";
        let entries: Vec<_> =
            fish_entries(input.split(|&byte| byte == b'\n').map(<[u8]>::to_vec)).collect();
        assert_eq!(entries[0].command, b"printf '%s\\n' a: # b\ngit status");
        assert_eq!(entries[0].timestamp, Some(123));
        assert_eq!(entries[1].command, b"jj log");
        assert_eq!(entries[1].timestamp, None);
        assert_eq!(entries[2].timestamp, Some(456));
    }

    #[test]
    fn zsh_reads_plain_and_extended_entries_with_multiline_commands() {
        let input = br"man git
: 123:0;git status\
: followed by another line
jj log
: 456:1;printf '%s; %s' foo bar";
        let entries: Vec<_> =
            zsh_entries(input.split(|&byte| byte == b'\n').map(<[u8]>::to_vec)).collect();
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].command, b"man git");
        assert_eq!(entries[0].timestamp, None);
        assert_eq!(
            entries[1].command,
            b"git status\n: followed by another line"
        );
        assert_eq!(entries[1].timestamp, Some(123));
        assert_eq!(entries[2].command, b"jj log");
        assert_eq!(entries[3].command, b"printf '%s; %s' foo bar");
        assert_eq!(entries[3].timestamp, Some(456));
    }
}

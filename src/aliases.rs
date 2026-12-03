use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::Path,
};

use shlex::bytes;

#[derive(Default)]
pub struct Aliases(HashMap<String, Option<Alias>>);

struct Alias {
    command: String,
    args: Vec<Vec<u8>>,
    use_literal_command: bool,
}

impl Aliases {
    pub fn read(path: &Path) -> io::Result<Self> {
        if path == Path::new("-") {
            return Self::parse(io::stdin().lock());
        }
        if !fs::metadata(path)?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a regular file",
            ));
        }
        Self::parse(BufReader::new(File::open(path)?))
    }

    pub fn parse(reader: impl BufRead) -> io::Result<Self> {
        let mut aliases = Self::default();
        for line in reader.split(b'\n') {
            let line = line?;
            let Some(words) = bytes::split(&line) else {
                continue;
            };
            let (name, body) = match words.as_slice() {
                [alias, definition] if alias == b"alias" => {
                    let Some(equals) = definition.iter().position(|&byte| byte == b'=') else {
                        continue;
                    };
                    (&definition[..equals], &definition[equals + 1..])
                }
                [alias, name, body] if alias == b"alias" => (name.as_slice(), body.as_slice()),
                _ => continue,
            };
            let Ok(name) = std::str::from_utf8(name) else {
                continue;
            };
            if !name.is_empty() && !name.starts_with('-') && !name.contains(char::is_whitespace) {
                aliases.0.insert(name.to_owned(), Alias::parse(body));
            }
        }
        Ok(aliases)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn resolve(&self, name: &str) -> Option<(&str, Vec<Vec<u8>>)> {
        let mut current = name;
        let mut prefixes = Vec::new();
        // Bound lookup chains, including indirect alias cycles.
        for _ in 0..32 {
            let alias = self.0.get(current)?.as_ref()?;
            prefixes.push(alias.args.as_slice());
            let target = alias.command.as_str();
            if alias.use_literal_command || target == current || !self.contains(target) {
                let args = prefixes.into_iter().rev().flatten().cloned().collect();
                return Some((target, args));
            }
            current = target;
        }
        None
    }
}

impl Alias {
    fn parse(body: &[u8]) -> Option<Self> {
        // Treat snapshots as data. Only interpret one literal command and its fixed arguments.
        if body.iter().any(|byte| b"$`;&|<>()\n\r\0".contains(byte)) {
            return None;
        }
        let mut words = bytes::split(body)?.into_iter().peekable();
        let mut command = words.next()?;
        let use_literal_command = matches!(command.as_slice(), b"command" | b"builtin");
        if use_literal_command {
            words.next_if(|word| word == b"--");
            command = words.next()?;
        }
        let command = String::from_utf8(command).ok()?;
        if command.is_empty() || command.starts_with('-') || command.contains(char::is_whitespace) {
            return None;
        }
        Some(Self {
            command,
            args: words.collect(),
            use_literal_command,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_snapshots_resolve_chains_and_self_aliases_with_arguments() {
        let aliases = Aliases::parse(
            br#"alias gc='g commit'
alias g 'command git -C "my repo"'
alias ls='ls -l'
alias jlog 'command -- jj log'
"#
            .as_slice(),
        )
        .unwrap();

        assert_eq!(
            aliases.resolve("gc"),
            Some((
                "git",
                [b"-C".to_vec(), b"my repo".to_vec(), b"commit".to_vec()].to_vec()
            ))
        );
        assert_eq!(aliases.resolve("ls"), Some(("ls", vec![b"-l".to_vec()])));
        assert_eq!(aliases.resolve("jlog"), Some(("jj", vec![b"log".to_vec()])));
    }

    #[test]
    fn scripts_operators_and_cyclic_aliases_are_never_resolved() {
        let aliases = Aliases::parse(
            br#"alias dynamic='git $(anything)'
alias pipeline 'git log | head'
alias -g P='|'
alias a=b
alias b=a
source .zshrc
"#
            .as_slice(),
        )
        .unwrap();
        for name in ["dynamic", "pipeline", "a", "b"] {
            assert!(aliases.contains(name));
            assert!(aliases.resolve(name).is_none());
        }
        assert!(!aliases.contains("P"));
        assert!(!aliases.contains("source"));
    }
}

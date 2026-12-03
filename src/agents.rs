use std::path::Path;

#[derive(Clone, Copy)]
pub enum Launch {
    Codex,
    Claude,
    MistralVibe,
    Nix,
}

impl Launch {
    pub fn from_command(command: &str) -> Option<Self> {
        let name = Path::new(command).file_name()?.to_str()?;
        match name {
            "nix" => return Some(Self::Nix),
            "vibe" | "mistral-vibe" => return Some(Self::MistralVibe),
            _ => {}
        }
        // Match whole words in wrapper names such as claude-max or codex.sh.
        name.split(|ch: char| !ch.is_alphanumeric() && ch != '_')
            .find_map(|word| match word {
                "codex" => Some(Self::Codex),
                "claude" => Some(Self::Claude),
                _ => None,
            })
    }

    fn nix_run(args: &[Vec<u8>]) -> Option<(Self, &[Vec<u8>])> {
        let mut args = args.iter();
        let mut run = false;
        let (installable, forwarded) = loop {
            let arg = args.next()?;
            match arg.as_slice() {
                b"run" if !run => run = true,
                b"--" if run => break (args.next()?, args.as_slice()),
                b"--" => return None,
                b"--option" | b"--override-input" | b"--override-flake" | b"--arg"
                | b"--argstr" | b"--arg-from-file" => {
                    args.nth(1)?;
                }
                b"-I"
                | b"-f"
                | b"-j"
                | b"--include"
                | b"--file"
                | b"--max-jobs"
                | b"--cores"
                | b"--builders"
                | b"--system"
                | b"--log-format"
                | b"--experimental-features"
                | b"--extra-experimental-features"
                | b"--inputs-from"
                | b"--update-input"
                | b"--arg-from-stdin"
                | b"--expr"
                | b"--store" => {
                    args.next()?;
                }
                [b'-', ..] => {}
                _ if run => {
                    let tail = args.as_slice();
                    let forwarded = tail
                        .iter()
                        .position(|arg| arg == b"--")
                        .map_or(&[][..], |at| &tail[at + 1..]);
                    break (arg, forwarded);
                }
                _ => return None,
            }
        };

        let installable = std::str::from_utf8(installable).ok()?;
        let (_, attr) = installable.rsplit_once('#')?;
        let package = attr.rsplit('.').next()?;
        match Self::from_command(package)? {
            Self::Nix => None,
            agent => Some((agent, forwarded)),
        }
    }
}

#[derive(Default)]
pub struct Usage {
    codex: u64,
    claude: u64,
    mistral_vibe: u64,
    pub claude_skip_permissions: u64,
    pub vibe_yolo: u64,
}

impl Usage {
    pub fn record(&mut self, launch: Launch, args: &[Vec<u8>]) {
        let end = args
            .iter()
            .position(|arg| matches!(arg.as_slice(), b";" | b"&&" | b"||" | b"|" | b"|&" | b"&"));
        let args = &args[..end.unwrap_or(args.len())];
        let (launch, args) = if matches!(launch, Launch::Nix) {
            let Some(run) = Launch::nix_run(args) else {
                return;
            };
            run
        } else {
            (launch, args)
        };

        let has_flag = |flag: &[u8]| {
            args.iter()
                .take_while(|arg| *arg != b"--")
                .any(|arg| arg == flag)
        };
        match launch {
            Launch::Codex => self.codex += 1,
            Launch::Claude => {
                self.claude += 1;
                self.claude_skip_permissions +=
                    u64::from(has_flag(b"--dangerously-skip-permissions"));
            }
            Launch::MistralVibe => {
                self.mistral_vibe += 1;
                self.vibe_yolo += u64::from(has_flag(b"--yolo"));
            }
            Launch::Nix => {}
        }
    }

    pub fn summary(&self) -> String {
        [
            ("Codex", self.codex),
            ("Claude", self.claude),
            ("Mistral Vibe", self.mistral_vibe),
        ]
        .into_iter()
        .filter(|&(_, count)| count > 0)
        .map(|(name, count)| format!("{name} ×{count}"))
        .collect::<Vec<_>>()
        .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(usage: &mut Usage, line: &[u8]) {
        let words = shlex::bytes::split(line).unwrap();
        if let Some(launch) = Launch::from_command(std::str::from_utf8(&words[0]).unwrap()) {
            usage.record(launch, &words[1..]);
        }
    }

    #[test]
    fn counts_wrappers_and_nix_run_with_forwarded_flags() {
        let mut usage = Usage::default();
        for line in [
            b"/bin/claude-max --dangerously-skip-permissions".as_slice(),
            b"claude --allow-dangerously-skip-permissions",
            b"nix run github:numtide/llm-agents.nix#mistral-vibe",
            br#"nix --extra-experimental-features "nix-command flakes" run --accept-flake-config github:numtide/llm-agents.nix#mistral-vibe -- --yolo"#,
            b"nix run -- github:numtide/llm-agents.nix#mistral-vibe --yolo",
            b"vibe --yolo",
            b"codex",
        ] {
            record(&mut usage, line);
        }
        assert_eq!(usage.summary(), "Codex ×1, Claude ×2, Mistral Vibe ×4");
        assert_eq!(usage.claude_skip_permissions, 1);
        assert_eq!(usage.vibe_yolo, 3);
    }

    #[test]
    fn ignores_substrings_other_nix_commands_and_unrelated_flags() {
        let mut usage = Usage::default();
        for line in [
            b"notclaude-max --dangerously-skip-permissions".as_slice(),
            b"/claude/utils/echo --dangerously-skip-permissions",
            b"nix build github:numtide/llm-agents.nix#mistral-vibe",
            b"nix run .#unrelated -- github:numtide/llm-agents.nix#mistral-vibe --yolo",
            b"nix run --override-input src github:numtide/llm-agents.nix#mistral-vibe .#unrelated",
            b"claude-max -- --dangerously-skip-permissions",
            b"claude-max | echo --dangerously-skip-permissions",
            br#"vibe --prompt "What does --yolo do?""#,
            b"nix run github:numtide/llm-agents.nix#mistral-vibe --yolo",
        ] {
            record(&mut usage, line);
        }
        assert_eq!(usage.summary(), "Claude ×2, Mistral Vibe ×2");
        assert_eq!(usage.claude_skip_permissions, 0);
        assert_eq!(usage.vibe_yolo, 0);
    }
}

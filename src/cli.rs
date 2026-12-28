use crate::error::{Result, RustyError};
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    List {
        path: PathBuf,
        recursive: bool,
        hidden: bool,
    },
    Tree {
        path: PathBuf,
        max_depth: Option<usize>,
        hidden: bool,
    },
    Copy {
        sources: Vec<PathBuf>,
        dest: PathBuf,
        recursive: bool,
        force: bool,
    },
    Move {
        sources: Vec<PathBuf>,
        dest: PathBuf,
        force: bool,
    },
    Remove {
        paths: Vec<PathBuf>,
        recursive: bool,
        force: bool,
    },
    Mkdir {
        paths: Vec<PathBuf>,
    },
    Touch {
        paths: Vec<PathBuf>,
    },
    Stats {
        path: PathBuf,
    },
    Find {
        root: PathBuf,
        name: Option<String>,
        extension: Option<String>,
        max_depth: Option<usize>,
    },
    Hash {
        path: PathBuf,
    },
    Cat {
        path: PathBuf,
    },
    Help,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub command: Command,
}

pub const USAGE: &str = "\
rusty-files - dependency-free file toolkit

USAGE:
    rusty-files <COMMAND> [OPTIONS] [PATHS...]

COMMANDS:
    list, ls       List directory entries        [-r|--recursive] [-a|--all] [path]
    tree           Print directory tree          [-d|--depth N] [-a|--all] [path]
    copy, cp       Copy files or directories     [-r|--recursive] [-f|--force] <sources...> <dest>
    move, mv       Move files or directories     [-f|--force] <sources...> <dest>
    remove, rm     Remove files or directories   [-r|--recursive] [-f|--force] <paths...>
    mkdir, md      Create directories            <paths...>
    touch          Create empty files            <paths...>
    stats, stat    Summarize size and counts     [path]
    find           Search by name/extension      [--name SUBSTR] [--ext EXT] [--depth N] [root]
    hash           Print SHA-256 hex digest      <path>
    cat            Print file contents           <path>
    help           Show this message
";

fn parse_depth(raw: &str) -> Result<usize> {
    raw.parse::<usize>()
        .map_err(|_| RustyError::invalid(format!("invalid depth: {}", raw)))
}

pub fn parse<I, S>(iter: I) -> Result<Args>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut tokens = iter.into_iter().map(Into::into);
    let command_name = tokens.next().unwrap_or_else(|| "help".to_string());

    let mut flags = Vec::new();
    let mut positionals = Vec::new();
    let mut depth = None;
    let mut name = None;
    let mut extension = None;
    let mut tokens = tokens.peekable();
    while let Some(token) = tokens.next() {
        match token.as_str() {
            "-d" | "--depth" => {
                if depth.is_some() {
                    return Err(RustyError::invalid(format!("duplicate option {}", token)));
                }
                let raw = tokens
                    .next()
                    .ok_or_else(|| RustyError::invalid(format!("missing value for {}", token)))?;
                depth = Some(parse_depth(&raw)?);
            }
            "-n" | "--name" => {
                if name.is_some() {
                    return Err(RustyError::invalid(format!("duplicate option {}", token)));
                }
                let raw = tokens
                    .next()
                    .ok_or_else(|| RustyError::invalid(format!("missing value for {}", token)))?;
                name = Some(raw);
            }
            "-e" | "--ext" => {
                if extension.is_some() {
                    return Err(RustyError::invalid(format!("duplicate option {}", token)));
                }
                let raw = tokens
                    .next()
                    .ok_or_else(|| RustyError::invalid(format!("missing value for {}", token)))?;
                extension = Some(raw);
            }
            _ if token.starts_with('-') && token.len() > 1 => flags.push(token),
            _ => positionals.push(PathBuf::from(token)),
        }
    }

    let has = |short: &str, long: &str| flags.iter().any(|f| f == short || f == long);

    let command = match command_name.as_str() {
        "help" | "--help" | "-h" => Command::Help,
        "list" | "ls" => Command::List {
            path: positionals
                .first()
                .cloned()
                .unwrap_or_else(|| PathBuf::from(".")),
            recursive: has("-r", "--recursive"),
            hidden: has("-a", "--all"),
        },
        "tree" => Command::Tree {
            path: positionals
                .first()
                .cloned()
                .unwrap_or_else(|| PathBuf::from(".")),
            max_depth: depth,
            hidden: has("-a", "--all"),
        },
        "copy" | "cp" => {
            if positionals.len() < 2 {
                return Err(RustyError::invalid(
                    "copy requires sources and a destination",
                ));
            }
            let dest = positionals.pop().unwrap();
            Command::Copy {
                sources: positionals,
                dest,
                recursive: has("-r", "--recursive"),
                force: has("-f", "--force"),
            }
        }
        "move" | "mv" => {
            if positionals.len() < 2 {
                return Err(RustyError::invalid(
                    "move requires sources and a destination",
                ));
            }
            let dest = positionals.pop().unwrap();
            Command::Move {
                sources: positionals,
                dest,
                force: has("-f", "--force"),
            }
        }
        "remove" | "rm" => {
            if positionals.is_empty() {
                return Err(RustyError::invalid("remove requires at least one path"));
            }
            Command::Remove {
                paths: positionals,
                recursive: has("-r", "--recursive"),
                force: has("-f", "--force"),
            }
        }
        "mkdir" | "md" => {
            if positionals.is_empty() {
                return Err(RustyError::invalid("mkdir requires at least one path"));
            }
            Command::Mkdir { paths: positionals }
        }
        "touch" => {
            if positionals.is_empty() {
                return Err(RustyError::invalid("touch requires at least one path"));
            }
            Command::Touch { paths: positionals }
        }
        "stats" | "stat" => Command::Stats {
            path: positionals
                .first()
                .cloned()
                .unwrap_or_else(|| PathBuf::from(".")),
        },
        "find" => Command::Find {
            root: positionals
                .first()
                .cloned()
                .unwrap_or_else(|| PathBuf::from(".")),
            name,
            extension,
            max_depth: depth,
        },
        "hash" => {
            let path = positionals
                .first()
                .ok_or_else(|| RustyError::invalid("hash requires a path"))?;
            Command::Hash { path: path.clone() }
        }
        "cat" => {
            let path = positionals
                .first()
                .ok_or_else(|| RustyError::invalid("cat requires a path"))?;
            Command::Cat { path: path.clone() }
        }
        other => return Err(RustyError::invalid(format!("unknown command: {}", other))),
    };

    Ok(Args { command })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_defaults() {
        let args = parse(["list"]).unwrap();
        assert_eq!(
            args.command,
            Command::List {
                path: PathBuf::from("."),
                recursive: false,
                hidden: false,
            }
        );
    }

    #[test]
    fn parses_copy_flags_and_destination() {
        let args = parse(["cp", "-r", "-f", "a", "b", "out"]).unwrap();
        assert_eq!(
            args.command,
            Command::Copy {
                sources: vec![PathBuf::from("a"), PathBuf::from("b")],
                dest: PathBuf::from("out"),
                recursive: true,
                force: true,
            }
        );
    }

    #[test]
    fn rejects_missing_values() {
        assert!(parse(["tree", "--depth"]).is_err());
        assert!(parse(["find", "--name"]).is_err());
    }
}

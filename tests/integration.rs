use rusty_files::{execute_to, parse, RustyError};
use std::fs;
use std::path::{Path, PathBuf};

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "rusty_files_{}_{}_{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn arg(&self, rel: &str) -> String {
        self.path(rel).to_string_lossy().into_owned()
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn run(&self, args: &[&str]) -> (String, rusty_files::Result<()>) {
        let parsed = parse(args.iter().copied()).unwrap();
        let mut output = Vec::new();
        let result = execute_to(&parsed.command, &mut output);
        (String::from_utf8(output).unwrap(), result)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn full_workflow() {
    let sandbox = Sandbox::new("workflow");
    sandbox.write("src/a.txt", b"alpha");
    sandbox.write("src/nested/b.rs", b"fn main() {}");
    sandbox.write("src/.hidden", b"secret");

    let (list, result) = sandbox.run(&["list", "-a", "-r", &sandbox.arg("src")]);
    assert!(result.is_ok());
    assert!(list.contains(".hidden"));
    assert!(list.contains("b.rs"));

    let (list, result) = sandbox.run(&["list", "-r", &sandbox.arg("src")]);
    assert!(result.is_ok());
    assert!(!list.contains(".hidden"));

    let (tree, result) = sandbox.run(&["tree", "-d", "1", &sandbox.arg("src")]);
    assert!(result.is_ok());
    assert!(tree.contains("└── nested"));
    assert!(!tree.contains("b.rs"));

    let (found, result) = sandbox.run(&["find", &sandbox.arg("src"), "--ext", "TXT"]);
    assert!(result.is_ok());
    assert_eq!(found.lines().count(), 1);
    assert!(found.contains("a.txt"));

    let (stats, result) = sandbox.run(&["stats", &sandbox.arg("src")]);
    assert!(result.is_ok());
    assert!(stats.contains("files:       3"));
    assert!(stats.contains("total size:"));
    assert!(stats.contains("(23 bytes)"));

    let (digest, result) = sandbox.run(&["hash", &sandbox.arg("src/a.txt")]);
    assert!(result.is_ok());
    assert!(digest.starts_with("8ed3f6ad685b959ead7022518e1af76cd816f8e8ec7ccdda1ed4018e8f2223f8"));

    let (cat, result) = sandbox.run(&["cat", &sandbox.arg("src/a.txt")]);
    assert!(result.is_ok());
    assert_eq!(cat, "alpha");

    let (_, result) = sandbox.run(&["copy", "-r", &sandbox.arg("src"), &sandbox.arg("copy")]);
    assert!(result.is_ok());
    assert_eq!(
        fs::read(sandbox.path("copy/nested/b.rs")).unwrap(),
        b"fn main() {}"
    );

    let (_, result) = sandbox.run(&["copy", &sandbox.arg("src/a.txt"), &sandbox.arg("copy")]);
    assert!(matches!(result, Err(RustyError::AlreadyExists(_))));

    let (_, result) = sandbox.run(&[
        "move",
        &sandbox.arg("copy/nested/b.rs"),
        &sandbox.arg("moved.rs"),
    ]);
    assert!(result.is_ok());
    assert!(!sandbox.path("copy/nested/b.rs").exists());
    assert_eq!(fs::read(sandbox.path("moved.rs")).unwrap(), b"fn main() {}");

    let (_, result) = sandbox.run(&["touch", &sandbox.arg("empty.dat")]);
    assert!(result.is_ok());
    assert!(sandbox.path("empty.dat").exists());

    let (_, result) = sandbox.run(&["mkdir", &sandbox.arg("new/deep")]);
    assert!(result.is_ok());
    assert!(sandbox.path("new/deep").is_dir());

    let (_, result) = sandbox.run(&["remove", &sandbox.arg("copy")]);
    assert!(matches!(result, Err(RustyError::InvalidInput(_))));

    let (_, result) = sandbox.run(&["remove", "-r", &sandbox.arg("copy")]);
    assert!(result.is_ok());
    assert!(!sandbox.path("copy").exists());

    let (_, result) = sandbox.run(&["remove", "-r", "-f", &sandbox.arg("nonexistent")]);
    assert!(result.is_ok());
}

#[test]
fn refuses_recursive_removal_of_root() {
    let sandbox = Sandbox::new("rootguard");
    let (_, result) = sandbox.run(&["remove", "-r", "/"]);
    assert!(matches!(result, Err(RustyError::UnsafeTarget(_))));
    assert!(Path::new("/").exists());
}

#[test]
fn help_prints_usage() {
    let sandbox = Sandbox::new("help");
    let (output, result) = sandbox.run(&["help"]);
    assert!(result.is_ok());
    assert!(output.contains("USAGE:"));
}

fn assert_digest_of(path: &Path, expected: &str) {
    assert_eq!(rusty_files::hash_file(path).unwrap(), expected);
}

#[test]
fn hashes_large_file_consistently() {
    let sandbox = Sandbox::new("hash");
    sandbox.write("big.bin", &vec![b'x'; 200_000]);
    assert_digest_of(
        &sandbox.path("big.bin"),
        "91e3faafd322bcdf160f3f0ce886acb092b9b9e2a1e8526b40f21a8898a8700b",
    );
}

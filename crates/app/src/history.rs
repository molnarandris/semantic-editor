//! A document's version history: a git repository stored in the `.sem`
//! zip under `.git/` (its folder as it is, with a non-bare config, so an
//! unzipped project is an ordinary git checkout). While a document is open
//! the repository lives in a private temporary folder; every
//! `REPACK_EVERY`th save packs its objects into one pack. Every save that
//! changes something is a commit on `main`; tags name versions ("arXiv
//! submission"). No GTK here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use git2::{ObjectType, Oid, Repository, Signature, Time};

/// The folder in the zip holding the repository.
pub const GIT_DIR: &str = ".git/";
const BRANCH: &str = "refs/heads/main";

/// How often a save rebuilds the pack: every this many saves.
const REPACK_EVERY: u32 = 8;

/// Zip entries: paths and contents.
pub type Entries = Vec<(String, Vec<u8>)>;

pub struct History {
    repo: Repository,
    /// Saves since the document was opened (see [`History::repack_due`]).
    saves: std::cell::Cell<u32>,
    // Deleted (with the repository) when the history is dropped; none
    // for one opened on a folder another history owns (see `open`).
    _dir: Option<tempfile::TempDir>,
}

/// One saved version: a commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub id: Oid,
    /// Seconds since the epoch, and the offset of its time zone in minutes.
    pub time: i64,
    pub offset: i32,
    pub message: String,
    /// Its tags' names, as typed.
    pub tags: Vec<String>,
}

fn err(e: impl std::fmt::Display) -> String {
    format!("version history: {e}")
}

impl History {
    /// An empty history.
    pub fn new() -> Result<Self, String> {
        let dir = tempfile::TempDir::new().map_err(err)?;
        let git = dir.path().join("git");
        let mut opts = git2::RepositoryInitOptions::new();
        opts.bare(true).initial_head("main");
        let repo = Repository::init_opts(&git, &opts).map_err(err)?;
        Ok(Self {
            repo,
            saves: Default::default(),
            _dir: Some(dir),
        })
    }

    /// The history stored in a zip: its `.git/` entries (paths without the
    /// prefix).
    pub fn from_entries(entries: &[(String, Vec<u8>)]) -> Result<Self, String> {
        let dir = tempfile::TempDir::new().map_err(err)?;
        let git = dir.path().join("git");
        for sub in ["objects/pack", "refs/heads", "refs/tags"] {
            std::fs::create_dir_all(git.join(sub)).map_err(err)?;
        }
        for (path, bytes) in entries {
            let target = git.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(err)?;
            }
            std::fs::write(target, bytes).map_err(err)?;
        }
        let repo = Repository::open_bare(&git).map_err(err)?;
        Ok(Self {
            repo,
            saves: Default::default(),
            _dir: Some(dir),
        })
    }

    /// The history in git folder `git` (another history's [`dir`]), left
    /// there when this one is dropped: for a save on another thread.
    ///
    /// [`dir`]: History::dir
    pub fn open(git: &Path) -> Result<Self, String> {
        Ok(Self {
            repo: Repository::open_bare(git).map_err(err)?,
            saves: Default::default(),
            _dir: None,
        })
    }

    /// Commit `files` (path, contents) as the new version, unless they are
    /// the same as the last one. Returns the new version's id.
    pub fn commit(
        &self,
        files: &[(String, Vec<u8>)],
        author: &str,
        message: &str,
    ) -> Result<Option<Oid>, String> {
        let tree = self.tree(files)?;
        let parent = self.head();
        if parent.as_ref().map(|c| c.tree_id()) == Some(tree) {
            return Ok(None);
        }
        let tree = self.repo.find_tree(tree).map_err(err)?;
        let sig = signature(author)?;
        let parents: Vec<&git2::Commit> = parent.iter().collect();
        let id = self
            .repo
            .commit(Some(BRANCH), &sig, &sig, message, &tree, &parents)
            .map_err(err)?;
        Ok(Some(id))
    }

    fn head(&self) -> Option<git2::Commit<'_>> {
        self.repo.find_reference(BRANCH).ok()?.peel_to_commit().ok()
    }

    /// The tree of `files`, folders made from their paths.
    fn tree(&self, files: &[(String, Vec<u8>)]) -> Result<Oid, String> {
        #[derive(Default)]
        struct Dir {
            files: Vec<(String, Oid)>,
            dirs: HashMap<String, Dir>,
        }
        fn write(repo: &Repository, dir: &Dir) -> Result<Oid, git2::Error> {
            let mut builder = repo.treebuilder(None)?;
            for (name, blob) in &dir.files {
                builder.insert(name, *blob, 0o100644)?;
            }
            for (name, sub) in &dir.dirs {
                builder.insert(name, write(repo, sub)?, 0o040000)?;
            }
            builder.write()
        }
        let mut root = Dir::default();
        for (path, bytes) in files {
            let blob = self.repo.blob(bytes).map_err(err)?;
            let mut parts: Vec<&str> = path.split('/').collect();
            let name = parts.pop().unwrap_or_default();
            let mut dir = &mut root;
            for part in parts {
                dir = dir.dirs.entry(part.to_string()).or_default();
            }
            dir.files.push((name.to_string(), blob));
        }
        write(&self.repo, &root).map_err(err)
    }

    /// The git folder while the document is open.
    pub fn dir(&self) -> PathBuf {
        self.repo.path().to_path_buf()
    }

    /// Whether this save rebuilds the pack: every [`REPACK_EVERY`]th.
    pub fn repack_due(&self) -> bool {
        let saves = self.saves.get() + 1;
        self.saves.set(saves);
        saves.is_multiple_of(REPACK_EVERY)
    }

    /// Delete `files` (what [`repack`] replaced) and open the repository
    /// again, so it reads the new pack.
    pub fn remove(&mut self, files: &[PathBuf]) -> Result<(), String> {
        for file in files {
            let _ = std::fs::remove_file(file);
        }
        self.repo = Repository::open_bare(self.repo.path()).map_err(err)?;
        Ok(())
    }

    /// The repository as zip entries (see [`entries_at`]), with `repack`
    /// its objects packed again first (see [`repack`]); and the files the
    /// new pack replaces, for the history that owns the folder to
    /// [`remove`](History::remove).
    pub fn entries(&self, repack: bool) -> Result<(Entries, Vec<PathBuf>), String> {
        let git = self.dir();
        let replaced = match repack {
            true => self::repack(&git)?,
            false => vec![],
        };
        Ok((entries_at(&git, &replaced)?, replaced))
    }

    /// The tags' refs and tag objects.
    fn tag_refs(&self) -> Result<Vec<(String, Oid)>, String> {
        let mut out = vec![];
        for r in self.repo.references_glob("refs/tags/*").map_err(err)? {
            let r = r.map_err(err)?;
            if let (Ok(name), Some(id)) = (r.name(), r.target()) {
                out.push((name.to_string(), id));
            }
        }
        Ok(out)
    }

    /// The commit a tag (or commit) id points to.
    fn target_of(&self, id: Oid) -> Result<Oid, String> {
        let object = self.repo.find_object(id, None).map_err(err)?;
        Ok(object.peel(ObjectType::Commit).map_err(err)?.id())
    }

    /// The saved versions, newest first, with their tags.
    pub fn versions(&self) -> Result<Vec<Version>, String> {
        let Some(head) = self.head() else {
            return Ok(vec![]);
        };
        let mut tags: HashMap<Oid, Vec<String>> = HashMap::new();
        for (name, id) in self.tag_refs()? {
            let shown = match self.repo.find_tag(id) {
                Ok(tag) => tag
                    .message()
                    .ok()
                    .flatten()
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                Err(_) => name.trim_start_matches("refs/tags/").to_string(),
            };
            tags.entry(self.target_of(id)?).or_default().push(shown);
        }
        let mut walk = self.repo.revwalk().map_err(err)?;
        walk.push(head.id()).map_err(err)?;
        let mut out = vec![];
        for id in walk {
            let commit = self.repo.find_commit(id.map_err(err)?).map_err(err)?;
            let time: Time = commit.time();
            out.push(Version {
                id: commit.id(),
                time: time.seconds(),
                offset: time.offset_minutes(),
                message: commit.message().unwrap_or_default().trim().to_string(),
                tags: tags.remove(&commit.id()).unwrap_or_default(),
            });
        }
        Ok(out)
    }

    /// Tag version `id` with `name` (as typed; the ref gets a safe form of
    /// it). An existing tag of the same name moves.
    pub fn tag(&self, id: Oid, name: &str, author: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(err("a tag needs a name"));
        }
        let object = self.repo.find_object(id, None).map_err(err)?;
        let sig = signature(author)?;
        self.repo
            .tag(&ref_name(name), &object, &sig, name, true)
            .map_err(err)?;
        Ok(())
    }

    /// The files of version `id` (path, contents).
    pub fn files_at(&self, id: Oid) -> Result<Vec<(String, Vec<u8>)>, String> {
        let tree = self
            .repo
            .find_commit(id)
            .map_err(err)?
            .tree()
            .map_err(err)?;
        let mut out = vec![];
        let mut failed = None;
        tree.walk(git2::TreeWalkMode::PreOrder, |dir, entry| {
            if entry.kind() == Some(ObjectType::Blob) {
                let path = format!("{dir}{}", entry.name().unwrap_or_default());
                match self.repo.find_blob(entry.id()) {
                    Ok(blob) => out.push((path, blob.content().to_vec())),
                    Err(e) => failed = Some(e),
                }
            }
            git2::TreeWalkResult::Ok
        })
        .map_err(err)?;
        match failed {
            Some(e) => Err(err(e)),
            None => Ok(out),
        }
    }

    /// The version whose id starts with `short` (hex, at least 4 digits),
    /// if exactly one does.
    pub fn find(&self, short: &str) -> Result<Oid, String> {
        let short = short.trim().to_lowercase();
        if short.len() < 4 || !short.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("`{short}` is not a version id."));
        }
        let found: Vec<Oid> = self
            .versions()?
            .into_iter()
            .map(|v| v.id)
            .filter(|id| id.to_string().starts_with(&short))
            .collect();
        match found[..] {
            [id] => Ok(id),
            [] => Err(format!("There is no version {short}.")),
            _ => Err(format!(
                "Several versions start with {short}: give more digits."
            )),
        }
    }

    /// Where the repository is (tests).
    #[cfg(test)]
    fn path(&self) -> &std::path::Path {
        self.repo.path()
    }
}

/// Pack the objects of the repository at `git` into one new pack:
/// lossless compression that stores each version of a file as its
/// changes to another, so small, but slow (every object is compared with
/// the others). Opens the repository itself, so it can run on another
/// thread. Returns the files the new pack replaces (the old packs, the
/// loose objects), for [`History::remove`]; until then they stay.
pub fn repack(git: &Path) -> Result<Vec<PathBuf>, String> {
    let objects = git.join("objects");
    let mut old = vec![];
    for entry in std::fs::read_dir(&objects).map_err(err)? {
        let path = entry.map_err(err)?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let loose = name.len() == 2 && name.chars().all(|c| c.is_ascii_hexdigit());
        if loose || name == "pack" {
            old.extend(files_in(&path)?);
        }
    }
    let repo = Repository::open_bare(git).map_err(err)?;
    let Ok(head) = repo.find_reference(BRANCH).and_then(|r| r.peel_to_commit()) else {
        return Ok(vec![]);
    };
    let mut pack = repo.packbuilder().map_err(err)?;
    let mut walk = repo.revwalk().map_err(err)?;
    walk.push(head.id()).map_err(err)?;
    for r in repo.references_glob("refs/tags/*").map_err(err)? {
        let Some(tag) = r.map_err(err)?.target() else {
            continue;
        };
        let object = repo.find_object(tag, None).map_err(err)?;
        walk.push(object.peel(ObjectType::Commit).map_err(err)?.id())
            .map_err(err)?;
        pack.insert_object(tag, None).map_err(err)?;
    }
    pack.insert_walk(&mut walk).map_err(err)?;
    let new = tempfile::TempDir::new_in(git).map_err(err)?;
    pack.write(new.path(), 0o644).map_err(err)?;
    // The index last: git finds a pack by its index.
    let mut written = files_in(new.path())?;
    written.sort_by_key(|f| f.extension().is_some_and(|e| e == "idx"));
    let mut moved = vec![];
    for file in written {
        let to = objects
            .join("pack")
            .join(file.file_name().unwrap_or_default());
        std::fs::rename(&file, &to).map_err(err)?;
        moved.push(to);
    }
    old.retain(|f| !moved.contains(f));
    Ok(old)
}

/// The repository at `git` as zip entries (paths under `.git/`, without
/// the prefix): `HEAD`, its refs and objects as they are on disk but the
/// files in `skip`, and a non-bare config, so the unzipped folder is an
/// ordinary git checkout.
pub fn entries_at(git: &Path, skip: &[PathBuf]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = vec![(
        "config".to_string(),
        b"[core]\n\trepositoryformatversion = 0\n\tbare = false\n".to_vec(),
    )];
    let mut dirs = vec![git.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).map_err(err)? {
            let path = entry.map_err(err)?.path();
            let Ok(rel) = path.strip_prefix(git) else {
                continue;
            };
            let rel = rel.to_string_lossy().replace('\\', "/");
            let top = rel.split('/').next().unwrap_or_default();
            if !matches!(top, "HEAD" | "packed-refs" | "refs" | "objects") || skip.contains(&path) {
                continue;
            }
            match path.is_dir() {
                true => dirs.push(path),
                false => out.push((rel, std::fs::read(&path).map_err(err)?)),
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The files in folder `dir`.
fn files_in(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = vec![];
    for entry in std::fs::read_dir(dir).map_err(err)? {
        let path = entry.map_err(err)?.path();
        if path.is_file() {
            out.push(path);
        }
    }
    Ok(out)
}

/// The lines that differ between `old` and `new`, as a unified diff without
/// context (hunks only, no file names); empty if they are the same.
pub fn diff_lines(old: &str, new: &str) -> Result<String, String> {
    let mut opts = git2::DiffOptions::new();
    opts.context_lines(0);
    let mut patch =
        git2::Patch::from_buffers(old.as_bytes(), None, new.as_bytes(), None, Some(&mut opts))
            .map_err(err)?;
    let buf = patch.to_buf().map_err(err)?;
    let text = String::from_utf8_lossy(&buf);
    let Some(start) = text.find("@@") else {
        return Ok(String::new());
    };
    // A hunk's header without git's context (the line before it).
    let lines = text[start..]
        .lines()
        .map(|line| match line.strip_prefix("@@") {
            Some(rest) => match rest.find("@@") {
                Some(end) => &line[..end + 4],
                None => line,
            },
            None => line,
        });
    Ok(lines.map(|l| format!("{l}\n")).collect())
}

/// An author with `name` and no email address (user decision; libgit2
/// needs one, so the placeholder `none`).
fn signature(name: &str) -> Result<Signature<'static>, String> {
    let name = if name.trim().is_empty() {
        "Author"
    } else {
        name.trim()
    };
    Signature::now(name, "none").map_err(err)
}

/// A git ref name for a tag called `name`: letters, digits, `.`, `_`, `-`;
/// other chars become `-`.
fn ref_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| match c {
            c if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') => c,
            _ => '-',
        })
        .collect();
    let safe = safe.trim_matches(|c| c == '-' || c == '.').to_string();
    if safe.is_empty() { "tag".into() } else { safe }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(text: &str) -> Vec<(String, Vec<u8>)> {
        vec![
            ("document.json".into(), text.as_bytes().to_vec()),
            ("images/a.png".into(), vec![1, 2, 3]),
        ]
    }

    /// Commits on change only; tags with their typed names; stored as zip
    /// entries and read back with every version and tag.
    #[test]
    fn versions_and_tags() {
        let h = History::new().unwrap();
        assert!(h.versions().unwrap().is_empty());
        let first = h.commit(&files("one"), "Ada", "Saved").unwrap().unwrap();
        assert_eq!(
            h.commit(&files("one"), "Ada", "Saved").unwrap(),
            None,
            "unchanged"
        );
        let second = h.commit(&files("two"), "Ada", "Saved").unwrap().unwrap();
        h.tag(first, "arXiv submission", "Ada").unwrap();
        let versions = h.versions().unwrap();
        let ids: Vec<Oid> = versions.iter().map(|v| v.id).collect();
        assert_eq!(ids, [second, first]);
        assert_eq!(versions[1].tags, ["arXiv submission"]);
        assert_eq!(h.files_at(first).unwrap(), files("one"));

        // As it is: loose objects, no pack.
        let (entries, replaced) = h.entries(false).unwrap();
        assert!(replaced.is_empty());
        let names: Vec<&str> = entries.iter().map(|(p, _)| p.as_str()).collect();
        assert!(names.contains(&"HEAD") && names.contains(&"config"));
        assert!(!names.iter().any(|n| n.ends_with(".pack")));
        let back = History::from_entries(&entries).unwrap();
        assert_eq!(back.versions().unwrap(), versions);
        assert_eq!(back.files_at(second).unwrap(), files("two"));
        // And it goes on from there.
        let third = back
            .commit(&files("three"), "Ada", "Saved")
            .unwrap()
            .unwrap();
        assert_eq!(back.versions().unwrap()[0].id, third);
        assert!(back.path().exists());
    }

    /// Every `REPACK_EVERY`th save packs all objects into one pack, made
    /// as a save on another thread makes it (its own history of the same
    /// folder), the files it replaces removed after: no loose ones left,
    /// nothing lost, and commits go on after it.
    #[test]
    fn repacks_now_and_then() {
        let mut h = History::new().unwrap();
        let first = h.commit(&files("one"), "Ada", "Saved").unwrap().unwrap();
        h.tag(first, "draft", "Ada").unwrap();
        let due: Vec<bool> = (0..REPACK_EVERY).map(|_| h.repack_due()).collect();
        assert_eq!(due.iter().filter(|&&d| d).count(), 1);
        assert!(due[REPACK_EVERY as usize - 1]);
        for k in 1..REPACK_EVERY {
            h.commit(&files(&k.to_string()), "Ada", "Saved").unwrap();
        }
        let versions = h.versions().unwrap();
        let (entries, replaced) = std::thread::scope(|s| {
            let git = h.dir();
            s.spawn(move || History::open(&git).unwrap().entries(true).unwrap())
                .join()
                .unwrap()
        });
        h.remove(&replaced).unwrap();
        let objects: Vec<&str> = entries
            .iter()
            .map(|(p, _)| p.as_str())
            .filter(|p| p.starts_with("objects/"))
            .collect();
        assert_eq!(objects.len(), 2, "{objects:?}");
        assert!(objects.iter().all(|p| p.starts_with("objects/pack/")));
        assert_eq!(h.versions().unwrap(), versions);
        assert_eq!(h.files_at(first).unwrap(), files("one"));
        let back = History::from_entries(&entries).unwrap();
        assert_eq!(back.versions().unwrap(), versions);
        let next = h.commit(&files("next"), "Ada", "Saved").unwrap().unwrap();
        assert_eq!(h.versions().unwrap()[0].id, next);
    }

    #[test]
    fn tag_ref_names() {
        assert_eq!(ref_name("arXiv submission"), "arXiv-submission");
        assert_eq!(ref_name("v1.0"), "v1.0");
        assert_eq!(ref_name("  "), "tag");
        assert_eq!(ref_name("Journal: PRL / 2nd"), "Journal--PRL---2nd");
    }

    /// A version by the start of its id: unique, hex, long enough.
    #[test]
    fn find_by_short_id() {
        let h = History::new().unwrap();
        let first = h.commit(&files("one"), "Ada", "Saved").unwrap().unwrap();
        let short = &first.to_string()[..7];
        assert_eq!(h.find(short).unwrap(), first);
        assert_eq!(h.find(&short.to_uppercase()).unwrap(), first);
        assert!(h.find("abc").is_err(), "too short");
        assert!(h.find("xyz123").is_err(), "not hex");
    }

    /// Only the changed lines, in hunks without context.
    #[test]
    fn changed_lines() {
        assert_eq!(diff_lines("a\nb\nc\n", "a\nb\nc\n").unwrap(), "");
        let diff = diff_lines("a\nb\nc\n", "a\nB\nc\nd\n").unwrap();
        assert!(diff.starts_with("@@"), "{diff}");
        assert!(diff.contains("-b\n+B\n") && diff.contains("+d\n"), "{diff}");
        assert!(!diff.contains(" a\n"), "{diff}");
    }
}

//! Skills: short Markdown guides (and optional text reference files) that teach the video AI
//! specific formats and workflows. Compatible with the `SKILL.md` folder layout used by Claude
//! and other tools. Stored under `os::support_dir()/Skills/<slug>/`.
//!
//! Only regular text files are copied or read. Scripts and binaries are ignored, symlinks are
//! never followed, and nothing in a skill is ever executed.

use crate::jobs::{JobEvent, JobSender, write_whole};
use crate::state::AppState;
use genshorts_agent::ToolReply;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;

const TEXT_EXTS: [&str; 6] = ["md", "txt", "json", "csv", "yaml", "yml"];
const MAX_FILES_PER_SKILL: usize = 50;
const MAX_BYTES_PER_SKILL: u64 = 2 * 1024 * 1024;
const MAX_REPLY_CHARS: usize = 60_000;
const MAX_NOTE_SKILLS: usize = 40;
const MAX_NOTE_DESC_CHARS: usize = 200;

const BUILTIN_CARTOON: &str = include_str!("skills/cartoon-comedy-reel.md");
const BUILTIN_PRODUCT: &str = include_str!("skills/product-ad.md");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub on: bool,
    pub built_in: bool,
    /// Relative paths (forward slashes) of extra text files besides `SKILL.md`.
    pub files: Vec<String>,
    /// Disk folder for user skills; `None` for built-in skills.
    pub dir: Option<PathBuf>,
}

/// A parsed skill ready to be copied into the Skills folder.
#[derive(Clone, Debug)]
pub struct StagedSkill {
    pub slug: String,
    pub name: String,
    pub description: String,
    /// `(relative_path_with_forward_slashes, contents)` including `SKILL.md`.
    pub files: Vec<(String, Vec<u8>)>,
    pub left_out: usize,
}

/// Outcome of inspecting a user-selected path (folder, folder of skills, or single `.md`).
#[derive(Clone, Debug)]
pub struct ImportScan {
    pub staged: Vec<StagedSkill>,
    pub left_out: usize,
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedState {
    off: Vec<String>,
}

pub enum Event {
    Loaded { list: Vec<Skill>, off: HashSet<String> },
    Imported(ImportScan),
    Installed { skill: Skill, replaced: bool, note: Option<String> },
    Deleted { slug: String, name: String, result: Result<(), String> },
    Failed(String),
}

/// UI and runtime state for skills.
pub struct Skills {
    pub folder: PathBuf,
    pub list: Vec<Skill>,
    pub off: HashSet<String>,
    pub loaded: bool,
    /// Skills waiting for the user to confirm replacing an existing skill of the same name.
    pub pending_replace: Vec<StagedSkill>,
    /// Skill waiting for confirmation before moving to the Trash.
    pub deleting: Option<String>,
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl Default for Skills {
    fn default() -> Self {
        Self::new(skills_dir())
    }
}

impl Skills {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            list: built_in_skills(&HashSet::new()),
            off: HashSet::new(),
            loaded: false,
            pending_replace: Vec::new(),
            deleting: None,
            notice: None,
            error: None,
        }
    }

    pub fn by_name(&self, name: &str) -> Option<&Skill> {
        let wanted = name.trim().to_lowercase();
        self.list
            .iter()
            .find(|s| s.name.to_lowercase() == wanted || s.slug.to_lowercase() == wanted)
    }

    pub fn by_slug(&self, slug: &str) -> Option<&Skill> {
        self.list.iter().find(|s| s.slug == slug)
    }

    pub fn note(&self) -> String {
        let enabled: Vec<&Skill> = self.list.iter().filter(|s| s.on).take(MAX_NOTE_SKILLS).collect();
        if enabled.is_empty() {
            return String::new();
        }
        let mut out = String::from("Available skills (open any with `use_skill` when relevant):");
        for skill in enabled {
            let desc = cut_chars(skill.description.trim(), MAX_NOTE_DESC_CHARS);
            if desc.is_empty() {
                out.push_str(&format!("\n- {}", skill.name));
            } else {
                out.push_str(&format!("\n- {}: {desc}", skill.name));
            }
        }
        out
    }
}

pub fn skills_dir() -> PathBuf {
    crate::os::support_dir().join("Skills")
}

/// Generates a safe, stable folder name from a skill name.
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 60 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() { "skill".into() } else { trimmed }
}

/// Parsed YAML front matter (`name` and `description`) and Markdown body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrontMatter {
    pub name: Option<String>,
    pub description: Option<String>,
    pub body: String,
}

/// Parses `SKILL.md` front matter by hand: plain, single/double quoted, and `>`/`|` block values.
pub fn parse_front_matter(input: &str) -> FrontMatter {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input).replace("\r\n", "\n");
    let Some(rest) = text.strip_prefix("---\n") else {
        return FrontMatter { name: None, description: None, body: text };
    };
    let mut end_idx = None;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches('\n');
        if trimmed == "---" || trimmed == "..." {
            end_idx = Some((offset, offset + line.len()));
            break;
        }
        offset += line.len();
    }
    let Some((yaml_end, body_start)) = end_idx else {
        return FrontMatter { name: None, description: None, body: text };
    };
    let yaml = &rest[..yaml_end];
    let body = rest[body_start..].to_string();
    let fields = parse_yaml_fields(yaml);
    FrontMatter {
        name: fields.get("name").cloned().filter(|s| !s.is_empty()),
        description: fields.get("description").cloned().filter(|s| !s.is_empty()),
        body,
    }
}

fn parse_yaml_fields(yaml: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let lines: Vec<&str> = yaml.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') || line.starts_with(' ') || line.starts_with('\t') {
            i += 1;
            continue;
        }
        let Some((raw_key, raw_val)) = trimmed.split_once(':') else {
            i += 1;
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let val = raw_val.trim();
        if key != "name" && key != "description" {
            i += 1;
            continue;
        }
        if is_block_scalar(val) {
            let folded = val.starts_with('>');
            let chomp = val.chars().find(|c| *c == '-' || *c == '+');
            i += 1;
            let mut block_lines = Vec::new();
            let mut indent: Option<usize> = None;
            while i < lines.len() {
                let l = lines[i];
                if l.trim().is_empty() {
                    block_lines.push("");
                    i += 1;
                    continue;
                }
                let leading = l.bytes().take_while(|b| *b == b' ').count();
                if leading == 0 {
                    break;
                }
                let base = *indent.get_or_insert(leading);
                let cut = base.min(l.len());
                block_lines.push(&l[cut..]);
                i += 1;
            }
            let parsed = join_block_scalar(&block_lines, folded, chomp);
            map.insert(key, parsed);
            continue;
        }
        if let Some(quoted) = parse_quoted_scalar(val) {
            map.insert(key, quoted);
            i += 1;
            continue;
        }
        // Plain scalar (possibly with inline comment `# ...` after whitespace).
        let plain = strip_inline_comment(val).trim().to_string();
        map.insert(key, plain);
        i += 1;
    }
    map
}

fn is_block_scalar(val: &str) -> bool {
    let mut chars = val.chars();
    let Some(first) = chars.next() else { return false };
    if first != '>' && first != '|' {
        return false;
    }
    chars.all(|c| matches!(c, '-' | '+' | '0'..='9' | ' '))
}

fn join_block_scalar(lines: &[&str], folded: bool, chomp: Option<char>) -> String {
    let mut end = lines.len();
    while end > 0 && lines[end - 1].is_empty() {
        end -= 1;
    }
    let body = &lines[..end];
    if body.is_empty() {
        return String::new();
    }
    let mut out = if folded {
        let mut s = String::new();
        let mut prev_blank = false;
        for (idx, line) in body.iter().enumerate() {
            if line.is_empty() {
                if idx > 0 {
                    s.push('\n');
                }
                prev_blank = true;
            } else {
                if idx > 0 && !prev_blank {
                    s.push(' ');
                }
                s.push_str(line.trim_end());
                prev_blank = false;
            }
        }
        s
    } else {
        body.iter().map(|l| l.trim_end()).collect::<Vec<_>>().join("\n")
    };
    if chomp != Some('-') && chomp == Some('+') {
        let trailing = lines.len() - end;
        for _ in 0..trailing {
            out.push('\n');
        }
    }
    out.trim_matches('\n').trim().to_string()
}

fn parse_quoted_scalar(val: &str) -> Option<String> {
    if val.starts_with('"') {
        let inner = val.strip_prefix('"')?;
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => out.push(other),
                    None => break,
                }
            } else if c == '"' {
                return Some(out);
            } else {
                out.push(c);
            }
        }
        return Some(out);
    }
    if val.starts_with('\'') {
        let inner = val.strip_prefix('\'')?;
        let mut out = String::new();
        let mut chars = inner.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    out.push('\'');
                } else {
                    return Some(out);
                }
            } else {
                out.push(c);
            }
        }
        return Some(out);
    }
    None
}

fn strip_inline_comment(val: &str) -> &str {
    let bytes = val.as_bytes();
    for i in 1..bytes.len() {
        if bytes[i] == b'#' && bytes[i - 1].is_ascii_whitespace() {
            return &val[..i];
        }
    }
    val
}

fn is_text_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| TEXT_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

fn built_in_raw(slug: &str) -> Option<(&'static str, &'static str)> {
    match slug {
        "cartoon-comedy-reel" => Some(("Cartoon comedy reel", BUILTIN_CARTOON)),
        "product-ad" => Some(("Product ad", BUILTIN_PRODUCT)),
        _ => None,
    }
}

pub fn built_in_skills(off: &HashSet<String>) -> Vec<Skill> {
    [("cartoon-comedy-reel", BUILTIN_CARTOON), ("product-ad", BUILTIN_PRODUCT)]
        .into_iter()
        .map(|(slug, raw)| {
            let fm = parse_front_matter(raw);
            Skill {
                slug: slug.to_string(),
                name: fm.name.unwrap_or_else(|| slug.to_string()),
                description: fm.description.unwrap_or_default(),
                on: !off.contains(slug),
                built_in: true,
                files: Vec::new(),
                dir: None,
            }
        })
        .collect()
}

fn state_path(root: &Path) -> PathBuf {
    root.join("state.json")
}

fn load_off(root: &Path) -> HashSet<String> {
    std::fs::read(state_path(root))
        .ok()
        .and_then(|b| serde_json::from_slice::<SavedState>(&b).ok())
        .map(|s| s.off.into_iter().collect())
        .unwrap_or_default()
}

fn save_off(root: &Path, off: &HashSet<String>) -> Result<(), String> {
    let mut list: Vec<String> = off.iter().cloned().collect();
    list.sort();
    let json = serde_json::to_vec_pretty(&SavedState { off: list }).map_err(|e| e.to_string())?;
    write_whole(&state_path(root), &json).map_err(|e| e.to_string())
}

/// Loads built-in and user skills from `root`. *Blocking.*
pub fn load_from(root: &Path) -> (Vec<Skill>, HashSet<String>) {
    let off = load_off(root);
    let mut list = built_in_skills(&off);
    let mut entries: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for dir in entries {
        let Ok(meta) = std::fs::symlink_metadata(&dir) else { continue };
        if !meta.file_type().is_dir() {
            continue;
        }
        let Some(slug) = dir.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
        if built_in_raw(&slug).is_some() {
            continue;
        }
        let skill_md = dir.join("SKILL.md");
        let Ok(md_meta) = std::fs::symlink_metadata(&skill_md) else { continue };
        if !md_meta.file_type().is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&skill_md) else { continue };
        let fm = parse_front_matter(&raw);
        let name = fm.name.unwrap_or_else(|| slug.clone());
        let description = fm.description.unwrap_or_default();
        let files = list_extra_text_files(&dir);
        list.push(Skill {
            on: !off.contains(&slug),
            slug,
            name,
            description,
            built_in: false,
            files,
            dir: Some(dir),
        });
    }
    (list, off)
}

fn list_extra_text_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(canon_root) = std::fs::canonicalize(root) else { return out };
    walk_skill_files(&canon_root, &canon_root, &mut out, &mut 0, &mut 0, true);
    out.sort();
    out
}

fn walk_skill_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<String>,
    left_out: &mut usize,
    total_bytes: &mut u64,
    skip_skill_md: bool,
) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            *left_out += 1;
            continue;
        };
        let ft = meta.file_type();
        if ft.is_symlink() {
            *left_out += 1;
            continue;
        }
        if ft.is_dir() {
            if let Ok(canon) = std::fs::canonicalize(&path)
                && canon.starts_with(root)
            {
                walk_skill_files(root, &path, out, left_out, total_bytes, skip_skill_md);
            } else {
                *left_out += 1;
            }
            continue;
        }
        if !ft.is_file() || !is_text_ext(&path) {
            *left_out += 1;
            continue;
        }
        let Ok(canon) = std::fs::canonicalize(&path) else {
            *left_out += 1;
            continue;
        };
        let Ok(rel) = canon.strip_prefix(root) else {
            *left_out += 1;
            continue;
        };
        if !is_safe_relative(rel) {
            *left_out += 1;
            continue;
        }
        let rel_str = rel_to_slash(rel);
        if skip_skill_md && rel_str == "SKILL.md" {
            continue;
        }
        if out.len() >= MAX_FILES_PER_SKILL {
            *left_out += 1;
            continue;
        }
        if *total_bytes + meta.len() > MAX_BYTES_PER_SKILL {
            *left_out += 1;
            continue;
        }
        *total_bytes += meta.len();
        out.push(rel_str);
    }
}

fn is_safe_relative(rel: &Path) -> bool {
    let mut any = false;
    for c in rel.components() {
        match c {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.is_empty() || s.starts_with('.') || s.contains('\\') || s.contains('\0') {
                    return false;
                }
                any = true;
            }
            _ => return false,
        }
    }
    any
}

fn rel_to_slash(rel: &Path) -> String {
    rel.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Scans a dropped/chosen path: a single `.md` file, a folder holding `SKILL.md`,
/// or a folder containing multiple skill folders. *Blocking.*
pub fn scan_import(paths: &[PathBuf]) -> ImportScan {
    let mut scan = ImportScan { staged: Vec::new(), left_out: 0, problems: Vec::new() };
    for path in paths {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            scan.problems.push(format!("Couldn't read {}.", path.display()));
            continue;
        };
        if meta.file_type().is_symlink() {
            scan.left_out += 1;
            continue;
        }
        if meta.file_type().is_file() {
            match stage_single_md(path) {
                Ok(staged) => scan.staged.push(staged),
                Err(why) => scan.problems.push(why),
            }
            continue;
        }
        if meta.file_type().is_dir() {
            if path.join("SKILL.md").exists() {
                match stage_folder(path) {
                    Ok(staged) => {
                        scan.left_out += staged.left_out;
                        scan.staged.push(staged);
                    }
                    Err(why) => scan.problems.push(why),
                }
            } else {
                let mut found_any = false;
                let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .collect();
                entries.sort();
                for sub in entries {
                    let Ok(sm) = std::fs::symlink_metadata(&sub) else { continue };
                    if sm.file_type().is_dir() && sub.join("SKILL.md").exists() {
                        found_any = true;
                        match stage_folder(&sub) {
                            Ok(staged) => {
                                scan.left_out += staged.left_out;
                                scan.staged.push(staged);
                            }
                            Err(why) => scan.problems.push(why),
                        }
                    }
                }
                if !found_any {
                    scan.problems.push("That folder doesn't have a SKILL.md file.".into());
                }
            }
        }
    }
    scan
}

fn stage_single_md(path: &Path) -> Result<StagedSkill, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext != "md" {
        return Err("Choose a .md file or a folder with SKILL.md.".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("Couldn't read file: {e}"))?;
    if !meta.file_type().is_file() {
        return Err("Only regular text files can be added.".into());
    }
    if meta.len() > MAX_BYTES_PER_SKILL {
        return Err("That skill file is larger than 2 MB.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Couldn't read file: {e}"))?;
    let text = String::from_utf8(bytes.clone()).map_err(|_| "That file isn't plain UTF-8 text.".to_string())?;
    let fm = parse_front_matter(&text);
    let fallback = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "skill".into());
    let name = fm.name.unwrap_or(fallback);
    let slug = slugify(&name);
    if built_in_raw(&slug).is_some() {
        return Err(format!("“{name}” is a built-in skill name. Rename it before adding."));
    }
    Ok(StagedSkill {
        slug,
        name,
        description: fm.description.unwrap_or_default(),
        files: vec![("SKILL.md".into(), bytes)],
        left_out: 0,
    })
}

fn stage_folder(folder: &Path) -> Result<StagedSkill, String> {
    let canon_root = std::fs::canonicalize(folder).map_err(|e| format!("Couldn't open folder: {e}"))?;
    let skill_md = folder.join("SKILL.md");
    let md_meta = std::fs::symlink_metadata(&skill_md).map_err(|_| "That folder doesn't have a SKILL.md file.".to_string())?;
    if !md_meta.file_type().is_file() {
        return Err("SKILL.md must be a regular file, not a link or folder.".into());
    }
    let canon_md = std::fs::canonicalize(&skill_md).map_err(|e| format!("Couldn't read SKILL.md: {e}"))?;
    if !canon_md.starts_with(&canon_root) {
        return Err("SKILL.md points outside the skill folder.".into());
    }
    if md_meta.len() > MAX_BYTES_PER_SKILL {
        return Err("SKILL.md is larger than 2 MB.".into());
    }
    let md_bytes = std::fs::read(&canon_md).map_err(|e| format!("Couldn't read SKILL.md: {e}"))?;
    let md_text = String::from_utf8(md_bytes.clone()).map_err(|_| "SKILL.md isn't plain UTF-8 text.".to_string())?;
    let fm = parse_front_matter(&md_text);
    let fallback = folder
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "skill".into());
    let name = fm.name.unwrap_or(fallback);
    let slug = slugify(&name);
    if built_in_raw(&slug).is_some() {
        return Err(format!("“{name}” is a built-in skill name. Rename it before adding."));
    }

    let mut rel_files = Vec::new();
    let mut left_out = 0usize;
    let mut total_bytes = md_meta.len();
    walk_skill_files(&canon_root, &canon_root, &mut rel_files, &mut left_out, &mut total_bytes, true);

    let mut files = vec![("SKILL.md".into(), md_bytes)];
    for rel_str in rel_files {
        let mut target = canon_root.clone();
        for seg in rel_str.split('/') {
            target.push(seg);
        }
        let Ok(m) = std::fs::symlink_metadata(&target) else {
            left_out += 1;
            continue;
        };
        if !m.file_type().is_file() {
            left_out += 1;
            continue;
        }
        let Ok(canon) = std::fs::canonicalize(&target) else {
            left_out += 1;
            continue;
        };
        if !canon.starts_with(&canon_root) {
            left_out += 1;
            continue;
        }
        match std::fs::read(&canon) {
            Ok(bytes) if std::str::from_utf8(&bytes).is_ok() => files.push((rel_str, bytes)),
            _ => left_out += 1,
        }
    }

    Ok(StagedSkill {
        slug,
        name,
        description: fm.description.unwrap_or_default(),
        files,
        left_out,
    })
}

/// Installs a staged skill into `root/<slug>/`, replacing any previous copy of that slug. *Blocking.*
pub fn install_staged(root: &Path, staged: &StagedSkill) -> Result<Skill, String> {
    if built_in_raw(&staged.slug).is_some() {
        return Err(format!("“{}” is a built-in skill and can't be replaced.", staged.name));
    }
    let dest = root.join(&staged.slug);
    if dest.exists() {
        std::fs::remove_dir_all(&dest).map_err(|e| format!("Couldn't replace old skill: {e}"))?;
    }
    std::fs::create_dir_all(&dest).map_err(|e| format!("Couldn't create skill folder: {e}"))?;
    let mut extras = Vec::new();
    for (rel, bytes) in &staged.files {
        let rel_path = Path::new(rel);
        if !is_safe_relative(rel_path) {
            continue;
        }
        let target = dest.join(rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't create subfolder: {e}"))?;
        }
        std::fs::write(&target, bytes).map_err(|e| format!("Couldn't save {rel}: {e}"))?;
        if rel != "SKILL.md" {
            extras.push(rel.clone());
        }
    }
    extras.sort();
    Ok(Skill {
        slug: staged.slug.clone(),
        name: staged.name.clone(),
        description: staged.description.clone(),
        on: true,
        built_in: false,
        files: extras,
        dir: Some(dest),
    })
}

/// Moves a skill folder to the Trash (or into a temp dir during tests).
fn trash_skill_dir(dir: &Path) -> Result<(), String> {
    #[cfg(test)]
    {
        let bin = crate::os::support_dir().join("Trash");
        std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        let name = dir.file_name().unwrap_or_default();
        let mut target = bin.join(name);
        if target.exists() {
            target = bin.join(format!("{}-{}", name.to_string_lossy(), std::process::id()));
        }
        if target.exists() {
            let _ = std::fs::remove_dir_all(&target);
        }
        std::fs::rename(dir, &target).map_err(|e| e.to_string())
    }
    #[cfg(not(test))]
    {
        rune::trash_paths([dir]).map_err(|e| format!("Couldn't move it to the {}: {e}", crate::os::TRASH))
    }
}

pub fn left_out_message(count: usize) -> Option<String> {
    if count == 0 {
        return None;
    }
    let noun = if count == 1 { "file" } else { "files" };
    Some(format!("Left out {count} {noun}: Genshorts only reads a skill's text"))
}

/// Safely reads a file from a skill. Rejects any path traversal, symlink, absolute path, or
/// file outside that skill's folder.
pub fn read_skill_file(skill: &Skill, file: Option<&str>) -> Result<String, String> {
    if let Some(rel) = file.map(str::trim).filter(|f| !f.is_empty()) {
        if rel.contains('\0') || rel.contains('\\') || rel.starts_with('/') {
            return Err("That file path isn't inside this skill.".into());
        }
        let rel_path = Path::new(rel);
        if !is_safe_relative(rel_path) {
            return Err("That file path isn't inside this skill.".into());
        }
        if skill.built_in {
            if rel == "SKILL.md" {
                let (_, raw) = built_in_raw(&skill.slug).ok_or("Unknown built-in skill.")?;
                return Ok(cut_chars(raw, MAX_REPLY_CHARS));
            }
            return Err(format!("“{}” has no file named “{rel}”.", skill.name));
        }
        let Some(dir) = skill.dir.as_deref() else {
            return Err("That skill's folder isn't available.".into());
        };
        let canon_root = std::fs::canonicalize(dir).map_err(|_| "That skill's folder couldn't be opened.".to_string())?;
        let candidate = canon_root.join(rel_path);
        let meta = std::fs::symlink_metadata(&candidate).map_err(|_| format!("“{}” has no file named “{rel}”.", skill.name))?;
        if !meta.file_type().is_file() {
            return Err("Only regular text files inside the skill can be opened.".into());
        }
        let canon = std::fs::canonicalize(&candidate).map_err(|_| "That file couldn't be read.".to_string())?;
        if !canon.starts_with(&canon_root) || !is_text_ext(&canon) {
            return Err("That file path isn't inside this skill.".into());
        }
        let raw = std::fs::read_to_string(&canon).map_err(|_| "That file isn't plain UTF-8 text.".to_string())?;
        return Ok(cut_chars(&raw, MAX_REPLY_CHARS));
    }

    // Default: SKILL.md plus list of other files.
    let mut out = if skill.built_in {
        let (_, raw) = built_in_raw(&skill.slug).ok_or("Unknown built-in skill.")?;
        raw.to_string()
    } else {
        let Some(dir) = skill.dir.as_deref() else {
            return Err("That skill's folder isn't available.".into());
        };
        let md = dir.join("SKILL.md");
        let meta = std::fs::symlink_metadata(&md).map_err(|_| "SKILL.md is missing.".to_string())?;
        if !meta.file_type().is_file() {
            return Err("SKILL.md isn't a regular file.".into());
        }
        std::fs::read_to_string(&md).map_err(|_| "SKILL.md couldn't be read.".to_string())?
    };
    if !skill.files.is_empty() {
        out.push_str("\n\nOther files in this skill (open with `file`):\n");
        for f in &skill.files {
            out.push_str(&format!("- {f}\n"));
        }
    }
    Ok(cut_chars(&out, MAX_REPLY_CHARS))
}

fn cut_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

pub fn spawn_load(sender: JobSender, folder: PathBuf) {
    thread::spawn(move || {
        let (list, off) = load_from(&folder);
        sender.send(JobEvent::Skills(Event::Loaded { list, off }));
    });
}

pub fn spawn_scan_import(sender: JobSender, paths: Vec<PathBuf>) {
    thread::spawn(move || {
        let scan = scan_import(&paths);
        sender.send(JobEvent::Skills(Event::Imported(scan)));
    });
}

pub fn spawn_install(sender: JobSender, folder: PathBuf, staged: StagedSkill, replaced: bool) {
    thread::spawn(move || {
        let note = left_out_message(staged.left_out);
        match install_staged(&folder, &staged) {
            Ok(skill) => sender.send(JobEvent::Skills(Event::Installed { skill, replaced, note })),
            Err(why) => sender.send(JobEvent::Skills(Event::Failed(why))),
        }
    });
}

pub fn spawn_save_off(folder: PathBuf, off: HashSet<String>) {
    thread::spawn(move || {
        let _ = save_off(&folder, &off);
    });
}

pub fn spawn_delete(sender: JobSender, slug: String, name: String, dir: PathBuf) {
    thread::spawn(move || {
        let result = trash_skill_dir(&dir);
        sender.send(JobEvent::Skills(Event::Deleted { slug, name, result }));
    });
}

pub fn tool_use_skill(state: &AppState, args: &Value, reply_tx: Sender<ToolReply>) {
    let name = args.get("name").and_then(Value::as_str).unwrap_or("").trim();
    let file = args.get("file").and_then(Value::as_str).map(str::to_string);
    if name.is_empty() {
        let _ = reply_tx.send(ToolReply::error("Provide the skill's `name`."));
        return;
    }
    let Some(skill) = state.skills.by_name(name).cloned() else {
        let _ = reply_tx.send(ToolReply::error(format!("There is no skill named “{name}”.")));
        return;
    };
    if !skill.on {
        let _ = reply_tx.send(ToolReply::error(format!("The skill “{}” is switched off.", skill.name)));
        return;
    }
    thread::spawn(move || {
        let reply = match read_skill_file(&skill, file.as_deref()) {
            Ok(text) => ToolReply::text(text),
            Err(why) => ToolReply::error(why),
        };
        let _ = reply_tx.send(reply);
    });
}

impl AppState {
    /// Switched-on skills and servers to append to the AI's first message. Empty when none are switched on.
    pub fn skills_note(&self) -> String {
        let servers: Vec<&str> = self.extras.servers.iter().filter(|s| s.on).map(|s| s.name.as_str()).collect();
        let mut note = self.skills.note();
        if !servers.is_empty() {
            if !note.is_empty() {
                note.push_str("\n\n");
            }
            note.push_str(&format!("Servers the person has added (see their tools with `extra_tools`): {}", servers.join(", ")));
        }
        note
    }

    pub fn toggle_skill(&mut self, slug: &str) {
        let Some(skill) = self.skills.list.iter_mut().find(|s| s.slug == slug) else { return };
        skill.on = !skill.on;
        if skill.on {
            self.skills.off.remove(slug);
        } else {
            self.skills.off.insert(slug.to_string());
        }
        spawn_save_off(self.skills.folder.clone(), self.skills.off.clone());
    }

    pub fn import_skills(&mut self, paths: Vec<PathBuf>) {
        self.skills.error = None;
        self.skills.notice = None;
        let Some(sender) = self.jobs_sender() else {
            self.skills.error = Some("Background jobs unavailable.".into());
            return;
        };
        spawn_scan_import(sender, paths);
    }

    pub fn confirm_replace_skill(&mut self, yes: bool) {
        let Some(staged) = self.skills.pending_replace.pop() else { return };
        if !yes {
            return;
        }
        if let Some(sender) = self.jobs_sender() {
            spawn_install(sender, self.skills.folder.clone(), staged, true);
        }
    }

    pub fn ask_delete_skill(&mut self, slug: &str) {
        if self.skills.by_slug(slug).is_some_and(|s| !s.built_in) {
            self.skills.deleting = Some(slug.to_string());
        }
    }

    pub fn delete_skill(&mut self, slug: &str) {
        self.skills.deleting = None;
        let Some(skill) = self.skills.by_slug(slug).cloned() else { return };
        if skill.built_in {
            return;
        }
        let Some(dir) = skill.dir else { return };
        if let Some(sender) = self.jobs_sender() {
            spawn_delete(sender, skill.slug, skill.name, dir);
        }
    }

    pub fn skills_event(&mut self, event: Event) {
        match event {
            Event::Loaded { list, off } => {
                self.skills.list = list;
                self.skills.off = off;
                self.skills.loaded = true;
            }
            Event::Imported(scan) => {
                if !scan.problems.is_empty() {
                    self.skills.error = Some(scan.problems.join(" "));
                }
                if let Some(note) = left_out_message(scan.left_out) {
                    self.skills.notice = Some(note.clone());
                    self.push_toast(note, false);
                }
                let Some(sender) = self.jobs_sender() else { return };
                for staged in scan.staged {
                    if self.skills.by_name(&staged.name).is_some() || self.skills.by_slug(&staged.slug).is_some() {
                        self.skills.pending_replace.push(staged);
                    } else {
                        spawn_install(sender.clone(), self.skills.folder.clone(), staged, false);
                    }
                }
            }
            Event::Installed { skill, replaced, note } => {
                let (name, slug) = (skill.name.clone(), skill.slug.clone());
                if let Some(existing) = self.skills.list.iter_mut().find(|s| s.slug == skill.slug) {
                    *existing = skill;
                } else {
                    self.skills.list.push(skill);
                }
                self.skills.off.remove(&slug);
                spawn_save_off(self.skills.folder.clone(), self.skills.off.clone());
                if let Some(note) = note {
                    self.skills.notice = Some(note);
                }
                let verb = if replaced { "Replaced" } else { "Added" };
                self.push_toast(format!("{verb} skill “{name}”"), false);
            }
            Event::Deleted { slug, name, result } => match result {
                Ok(()) => {
                    self.skills.list.retain(|s| s.slug != slug);
                    self.skills.off.remove(&slug);
                    spawn_save_off(self.skills.folder.clone(), self.skills.off.clone());
                    self.push_toast(format!("Moved “{name}” to the {}", crate::os::TRASH), false);
                }
                Err(why) => {
                    self.skills.error = Some(why.clone());
                    self.push_toast(why, true);
                }
            },
            Event::Failed(why) => {
                self.skills.error = Some(why.clone());
                self.push_toast(why, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "genshorts-skills-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_plain_quoted_and_block_front_matter() {
        let plain = "---\nname: Hook craft\ndescription: Open fast in the first two seconds # tip\n---\n# Body\nHello";
        let fm = parse_front_matter(plain);
        assert_eq!(fm.name.as_deref(), Some("Hook craft"));
        assert_eq!(fm.description.as_deref(), Some("Open fast in the first two seconds"));
        assert_eq!(fm.body, "# Body\nHello");

        let quoted = "---\nname: \"Caption: pro\"\ndescription: 'It''s crisp and readable'\n---\nText";
        let fm = parse_front_matter(quoted);
        assert_eq!(fm.name.as_deref(), Some("Caption: pro"));
        assert_eq!(fm.description.as_deref(), Some("It's crisp and readable"));

        let folded = "---\nname: Folded skill\ndescription: >-\n  First line\n  second line.\n\n  New para.\n---\nBody";
        let fm = parse_front_matter(folded);
        assert_eq!(fm.description.as_deref(), Some("First line second line.\nNew para."));

        let literal = "---\nname: Literal skill\ndescription: |\n  Line one\n  Line two\n---\nBody";
        let fm = parse_front_matter(literal);
        assert_eq!(fm.description.as_deref(), Some("Line one\nLine two"));
    }

    #[test]
    fn built_in_skills_parse_and_load() {
        let skills = built_in_skills(&HashSet::new());
        assert_eq!(skills.len(), 2);
        assert!(skills.iter().all(|s| s.on && s.built_in && !s.description.is_empty()));
        assert!(skills.iter().any(|s| s.name == "Cartoon comedy reel"));
        assert!(skills.iter().any(|s| s.name == "Product ad"));
        assert!(BUILTIN_CARTOON.lines().count() < 60);
        assert!(BUILTIN_PRODUCT.lines().count() < 60);
    }

    #[test]
    fn import_leaves_out_scripts_symlinks_and_parent_escapes() {
        let src = temp("import-src");
        let dst = temp("import-dst");
        let outside = temp("outside");
        let secret_file = outside.join("secret.md");
        std::fs::write(&secret_file, "TOP SECRET").unwrap();

        let skill_dir = src.join("my-skill");
        std::fs::create_dir_all(skill_dir.join("notes")).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: My Skill\ndescription: A safe test skill\n---\n# Guide\nUse this.",
        )
        .unwrap();
        std::fs::write(skill_dir.join("notes/tips.txt"), "Helpful tip").unwrap();
        std::fs::write(skill_dir.join("run.sh"), "#!/bin/sh\necho bad").unwrap();
        std::fs::write(skill_dir.join("tool.py"), "print('bad')").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret_file, skill_dir.join("escape.md")).unwrap();

        let scan = scan_import(std::slice::from_ref(&skill_dir));
        assert_eq!(scan.staged.len(), 1);
        let staged = &scan.staged[0];
        let expected_left_out = if cfg!(unix) { 3 } else { 2 };
        assert_eq!(staged.left_out, expected_left_out);
        assert_eq!(left_out_message(staged.left_out).as_deref(), Some(if cfg!(unix) {
            "Left out 3 files: Genshorts only reads a skill's text"
        } else {
            "Left out 2 files: Genshorts only reads a skill's text"
        }));

        let skill = install_staged(&dst, staged).unwrap();
        assert_eq!(skill.files, vec!["notes/tips.txt"]);
        assert!(!dst.join("my-skill/run.sh").exists());
        assert!(!dst.join("my-skill/tool.py").exists());
        assert!(!dst.join("my-skill/escape.md").exists());

        // use_skill reads SKILL.md and valid files, blocks traversal.
        let main_text = read_skill_file(&skill, None).unwrap();
        assert!(main_text.contains("# Guide"));
        assert!(main_text.contains("notes/tips.txt"));
        assert_eq!(read_skill_file(&skill, Some("notes/tips.txt")).unwrap(), "Helpful tip");
        assert!(read_skill_file(&skill, Some("../outside/secret.md")).is_err());
        assert!(read_skill_file(&skill, Some("notes/../../outside/secret.md")).is_err());
        assert!(read_skill_file(&skill, Some("/etc/passwd")).is_err());
        assert!(read_skill_file(&skill, Some("notes\\tips.txt")).is_err());

        // Delete moves to temp Trash in tests.
        trash_skill_dir(skill.dir.as_deref().unwrap()).unwrap();
        assert!(!dst.join("my-skill").exists());

        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dst);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn skills_note_truncates_and_respects_limit() {
        let mut s = Skills::new(temp("note"));
        s.list.clear();
        assert_eq!(s.note(), "");
        for i in 0..45 {
            s.list.push(Skill {
                slug: format!("s{i}"),
                name: format!("Skill {i}"),
                description: "x".repeat(300),
                on: true,
                built_in: false,
                files: Vec::new(),
                dir: None,
            });
        }
        let note = s.note();
        let lines: Vec<&str> = note.lines().collect();
        assert_eq!(lines.len(), 1 + MAX_NOTE_SKILLS);
        assert!(lines[0].contains("use_skill"));
        assert!(lines[1].len() <= "Skill 0: ".len() + 2 + MAX_NOTE_DESC_CHARS);
        let _ = std::fs::remove_dir_all(&s.folder);
    }
}

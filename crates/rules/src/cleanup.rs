//! Cleanup Rules (feature 3.3): named patterns that recognise reclaimable space, and
//! the Suggestions they make on a scanned Tree.
//!
//! Rules are TOML (see `rules/builtin.toml`). Matching looks only at the Tree, never
//! the disk: names, markers and locations are checked against what was scanned.

use std::fmt;
use std::path::PathBuf;

use serde::Deserialize;
use shifttree_core::{EntryId, EntryKind, SizeKind, Tree};

use crate::protected::{Key, Protected, Verdict, key_of};

/// How safe deleting what a rule matches is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Risk {
    Safe,
    Caution,
    DontTouch,
}

/// What `%NAME%` means in a rule's locations, e.g. `TEMP` → `C:\Users\Shen\AppData\Local\Temp`.
#[derive(Debug, Clone, Default)]
pub struct Vars(Vec<(String, PathBuf)>);

impl Vars {
    pub fn new<N: Into<String>, P: Into<PathBuf>>(pairs: impl IntoIterator<Item = (N, P)>) -> Self {
        Vars(
            pairs
                .into_iter()
                .map(|(n, p)| (n.into().to_uppercase(), p.into()))
                .collect(),
        )
    }

    /// This computer's locations, from Windows' own folder lookups.
    #[cfg(windows)]
    pub fn of_this_computer() -> Self {
        let places = crate::Places::of_this_computer(Vec::new());
        let moved = |name: &str| {
            places
                .moved
                .iter()
                .find(|(_, n)| n == name)
                .map(|(p, _)| p.clone())
        };
        let mut pairs: Vec<(String, PathBuf)> = Vec::new();
        let mut put = |n: &str, p: Option<PathBuf>| {
            if let Some(p) = p.filter(|p| !p.as_os_str().is_empty()) {
                pairs.push((n.into(), p));
            }
        };
        put("TEMP", Some(std::env::temp_dir()));
        put("LOCALAPPDATA", moved("AppData\\Local"));
        put("APPDATA", moved("AppData\\Roaming"));
        put("USERPROFILE", moved("profile"));
        put("PROGRAMDATA", Some(places.program_data.clone()));
        put("WINDIR", Some(places.windows.clone()));
        put("PROGRAMFILES", places.program_files.first().cloned());
        put("PROGRAMFILES(X86)", places.program_files.last().cloned());
        put(
            "SYSTEMDRIVE",
            std::env::var_os("SystemDrive")
                .map(|d| PathBuf::from(format!("{}\\", d.to_string_lossy()))),
        );
        Vars(pairs)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&PathBuf> {
        let name = name.to_uppercase();
        self.0.iter().find(|(n, _)| *n == name).map(|(_, p)| p)
    }
}

/// One Cleanup Rule.
#[derive(Debug, Clone)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub risk: Risk,
    pub why: String,
    /// The tool to use instead: ShiftTree never deletes these itself.
    pub command: Option<String>,
    kind: Option<EntryKind>,
    pattern: Glob,
    /// (from the parent folder?, names down from there)
    markers: Vec<(bool, Vec<String>)>,
    /// The folder the match is in must be one of these; empty = anywhere.
    pub(crate) under: Vec<Vec<Glob>>,
    /// Matches only folders no installed program seems to own; see [`crate::leftovers`].
    pub(crate) unowned: bool,
}

/// A mistake in a rules file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleError {
    /// From 1.
    pub line: usize,
    pub message: String,
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for RuleError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    rule: Vec<toml::Spanned<RawRule>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
enum RawKind {
    Folder,
    File,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    id: String,
    name: String,
    risk: Risk,
    why: String,
    kind: Option<RawKind>,
    #[serde(rename = "match")]
    pattern: String,
    #[serde(default)]
    markers: Vec<String>,
    #[serde(default)]
    under: Vec<String>,
    #[serde(default)]
    unowned: bool,
    command: Option<String>,
}

/// A set of Cleanup Rules, each with its own id.
#[derive(Debug, Clone, Default)]
pub struct RuleSet {
    rules: Vec<Rule>,
}

impl RuleSet {
    /// Reads rules from TOML text, expanding `%NAME%` locations with `vars`.
    pub fn parse(text: &str, vars: &Vars) -> Result<RuleSet, RuleError> {
        Self::parse_with(text, vars, false)
    }

    /// With `skip_unknown_places`, a rule naming a location this computer lacks is left
    /// out instead of failing the whole file.
    fn parse_with(
        text: &str,
        vars: &Vars,
        skip_unknown_places: bool,
    ) -> Result<RuleSet, RuleError> {
        let line_at = |offset: usize| text[..offset.min(text.len())].matches('\n').count() + 1;
        let file: File = toml::from_str(text).map_err(|e| RuleError {
            line: e.span().map_or(1, |s| line_at(s.start)),
            message: e.message().trim().to_owned(),
        })?;
        let mut rules: Vec<Rule> = Vec::new();
        for spanned in file.rule {
            let line = line_at(spanned.span().start);
            let raw = spanned.into_inner();
            let fail = |message: String| RuleError {
                line,
                message: format!("rule \"{}\": {message}", raw.id),
            };
            if rules.iter().any(|r| r.id == raw.id) {
                return Err(fail("the id is used twice".into()));
            }
            let markers = raw
                .markers
                .iter()
                .map(|m| {
                    marker(m).ok_or_else(|| {
                        fail(format!("marker \"{m}\" may use .. only once, at the start"))
                    })
                })
                .collect::<Result<_, _>>()?;
            let under = raw
                .under
                .iter()
                .map(|u| location(u, vars).map_err(|why| fail(format!("location \"{u}\": {why}"))))
                .collect::<Result<_, _>>();
            let under = match under {
                Err(_) if skip_unknown_places => continue,
                u => u?,
            };
            rules.push(Rule {
                kind: raw.kind.map(|k| match k {
                    RawKind::Folder => EntryKind::Folder,
                    RawKind::File => EntryKind::File,
                }),
                pattern: Glob::new(&raw.pattern),
                markers,
                under,
                unowned: raw.unowned,
                id: raw.id,
                name: raw.name,
                risk: raw.risk,
                why: raw.why,
                command: raw.command,
            });
        }
        Ok(RuleSet { rules })
    }

    /// ShiftTree's own rules.
    pub fn builtin(vars: &Vars) -> RuleSet {
        // Tested: the file is valid and every rule loads on Windows. Elsewhere, a rule
        // whose location is unknown is left out rather than losing them all.
        RuleSet::parse_with(include_str!("../rules/builtin.toml"), vars, true).unwrap_or_default()
    }

    /// These rules with `user`'s added; a user rule replaces the one with its id.
    pub fn with_user(mut self, user: RuleSet) -> RuleSet {
        for r in user.rules {
            match self.rules.iter_mut().find(|m| m.id == r.id) {
                Some(mine) => *mine = r,
                None => self.rules.push(r),
            }
        }
        self
    }

    /// As [`RuleSet::with_user`], from the text of the user's rules file. A broken file
    /// adds nothing and says why; these rules still apply.
    pub fn with_user_text(self, text: &str, vars: &Vars) -> (RuleSet, Option<RuleError>) {
        match RuleSet::parse(text, vars) {
            Ok(user) => (self.with_user(user), None),
            Err(e) => (self, Some(e)),
        }
    }

    pub fn get(&self, id: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.id == id)
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Rule> {
        self.rules.iter()
    }
}

/// `CACHEDIR.TAG`, `../Cargo.toml` or `sub/file`: from the match or its parent.
fn marker(m: &str) -> Option<(bool, Vec<String>)> {
    let m = m.replace('/', "\\");
    let (up, rest) = match m.strip_prefix("..\\") {
        Some(rest) => (true, rest),
        None => (false, m.as_str()),
    };
    let parts: Vec<String> = rest
        .split('\\')
        .filter(|p| !p.is_empty() && *p != ".")
        .map(str::to_owned)
        .collect();
    (!parts.is_empty() && !parts.iter().any(|p| p == "..")).then_some((up, parts))
}

/// A location such as `%LOCALAPPDATA%\pip` or `D:\Apps\**\logs`, as globs per component.
fn location(text: &str, vars: &Vars) -> Result<Vec<Glob>, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('%').ok_or("a % has no closing %")?;
        let name = &after[..end];
        let value = vars
            .get(name)
            .ok_or_else(|| format!("%{name}% is not a known location"))?;
        out.push_str(&value.to_string_lossy());
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    // `**\steamapps`: on any drive.
    let any_drive = out.replace('/', "\\");
    if let Some(rest) = any_drive.strip_prefix("**\\") {
        let key = key_of(&format!("x:\\{rest}"), &[]).ok_or("not a location")?;
        return Ok(std::iter::once(Glob::AnyDepth)
            .chain(key[1..].iter().map(|c| Glob::new(c)))
            .collect());
    }
    let key =
        key_of(&out, &[]).ok_or("not a full path such as C:\\Something, or **\\ for any drive")?;
    Ok(key.iter().map(|c| Glob::new(c)).collect())
}

/// A case-insensitive name pattern: `*` any run of characters, `?` one, and as a whole
/// location component `**` any number of folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Glob {
    Exact(String),
    Wild(Vec<char>),
    /// `*`: any name.
    Any,
    AnyDepth,
}

impl Glob {
    fn new(p: &str) -> Glob {
        let p = p.to_lowercase();
        if p == "**" {
            Glob::AnyDepth
        } else if p == "*" {
            Glob::Any
        } else if p.contains(['*', '?']) {
            Glob::Wild(p.chars().collect())
        } else {
            Glob::Exact(p)
        }
    }

    fn matches(&self, name: &str) -> bool {
        match self {
            Glob::AnyDepth | Glob::Any => true,
            Glob::Exact(e) => {
                if name.is_ascii() {
                    name.eq_ignore_ascii_case(e)
                } else {
                    name.to_lowercase() == *e
                }
            }
            Glob::Wild(p) => {
                let n: Vec<char> = name.to_lowercase().chars().collect();
                wild(p, &n)
            }
        }
    }
}

fn wild(p: &[char], n: &[char]) -> bool {
    let (mut pi, mut ni) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ni;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// Whether a folder's components match a location's.
fn location_matches(loc: &[Glob], key: &[String]) -> bool {
    match loc.split_first() {
        None => key.is_empty(),
        Some((Glob::AnyDepth, rest)) => {
            (0..=key.len()).any(|skip| location_matches(rest, &key[skip..]))
        }
        Some((g, rest)) => key
            .split_first()
            .is_some_and(|(k, krest)| g.matches(k) && location_matches(rest, krest)),
    }
}

/// An Entry a Cleanup Rule matched: reclaimable space to show the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub entry: EntryId,
    /// The rule's id.
    pub rule: String,
    /// The rule's Risk Level, raised by anything below.
    pub risk: Risk,
    pub why: String,
    pub command: Option<String>,
    /// Reasons the risk was raised: a Protected Path, a git repository.
    pub warnings: Vec<String>,
    /// Size on disk: what deleting frees.
    pub size: u64,
    /// When it (or anything inside it) last changed, in Unix seconds, if known.
    pub modified: Option<u32>,
}

const IN_GIT: &str = "inside a git repository; check it isn't tracked";

/// Every Suggestion the rules make on the Tree. Nothing inside a match is suggested
/// again; matches on Forbidden paths are dropped unless a tool is to do the deleting;
/// matches with nothing on disk are skipped.
pub fn suggest(tree: &Tree, rules: &RuleSet, protected: &Protected) -> Vec<Suggestion> {
    let mut out = Vec::new();
    let Some(root_key) = key_of(&format!("{}\\", tree.volume()), &[]) else {
        return out;
    };
    let base = root_key.len();
    // Which rules can match in a folder depends only on the folder's location, so it is
    // worked out once per folder, and the few different answers are shared.
    let mut sets = RuleSets::default();
    let root_set = sets.for_folder(rules, &root_key);
    let mut key = root_key;
    // Per stack item: the Entry, its depth below the root, and its folder's rules.
    let mut stack: Vec<(EntryId, usize, usize)> = tree
        .children(tree.root())
        .map(|c| (c, 1, root_set))
        .collect();
    while let Some((id, depth, set)) = stack.pop() {
        key.truncate(base + depth - 1); // the parent's components
        if let Some(s) = first_match(tree, rules, &sets.sets[set], protected, id, &mut key) {
            if let Some(s) = s {
                out.push(s);
            }
            continue;
        }
        if tree.kind(id) == EntryKind::Folder {
            key.push(tree.name(id).to_lowercase());
            let inner = sets.for_folder(rules, &key);
            stack.extend(tree.children(id).map(|c| (c, depth + 1, inner)));
        }
    }
    out
}

/// The rules that can match in a folder, by the folder's location, each different
/// list kept once.
#[derive(Default)]
struct RuleSets {
    sets: Vec<Vec<usize>>,
    ids: std::collections::HashMap<Vec<usize>, usize>,
}

impl RuleSets {
    fn for_folder(&mut self, rules: &RuleSet, key: &Key) -> usize {
        let set: Vec<usize> = (0..rules.rules.len())
            .filter(|&i| {
                let r = &rules.rules[i];
                !r.unowned
                    && (r.under.is_empty() || r.under.iter().any(|u| location_matches(u, key)))
            })
            .collect();
        if let Some(&id) = self.ids.get(&set) {
            return id;
        }
        self.sets.push(set.clone());
        self.ids.insert(set, self.sets.len() - 1);
        self.sets.len() - 1
    }
}

/// The first rule matching `id`, if any: `Some(None)` when it matched but nothing is
/// to be suggested (on a Forbidden path), so its contents are not looked at either.
fn first_match(
    tree: &Tree,
    rules: &RuleSet,
    candidates: &[usize],
    protected: &Protected,
    id: EntryId,
    parent_key: &mut Key,
) -> Option<Option<Suggestion>> {
    let name = tree.name(id);
    let rule = candidates.iter().map(|&i| &rules.rules[i]).find(|r| {
        r.kind.is_none_or(|k| k == tree.kind(id))
            && r.pattern.matches(name)
            && r.markers
                .iter()
                .all(|(up, parts)| has(tree, id, *up, parts))
    })?;
    let size = tree.size(id, SizeKind::OnDisk);
    if size == 0 {
        return Some(None);
    }
    let mut risk = rule.risk;
    let mut warnings = Vec::new();
    // Rules ShiftTree never deletes from (a tool's job, or Don't Touch) only explain space.
    if rule.command.is_none() && rule.risk != Risk::DontTouch {
        parent_key.push(name.to_lowercase());
        let verdict = protected.verdict_of(parent_key);
        parent_key.pop();
        match verdict {
            Verdict::Forbidden(_) => return Some(None),
            // A rule aimed at a place (`under`) knows it better than the general warning.
            Verdict::Caution(_) if !rule.under.is_empty() => {}
            Verdict::Caution(why) => {
                risk = risk.max(Risk::Caution);
                warnings.push(why);
            }
            Verdict::Allowed => {}
        }
        if risk == Risk::Safe && in_git_repository(tree, id) {
            risk = Risk::Caution;
            warnings.push(IN_GIT.into());
        }
    }
    Some(Some(Suggestion {
        entry: id,
        rule: rule.id.clone(),
        risk,
        why: rule.why.clone(),
        command: rule.command.clone(),
        warnings,
        size,
        modified: tree.modified(id),
    }))
}

fn has(tree: &Tree, id: EntryId, up: bool, parts: &[String]) -> bool {
    let mut at = if up { tree.parent(id) } else { Some(id) };
    for p in parts {
        at = at.and_then(|a| tree.child_named(a, p));
    }
    at.is_some()
}

fn in_git_repository(tree: &Tree, id: EntryId) -> bool {
    let mut at = tree.parent(id);
    while let Some(a) = at {
        if tree.child_named(a, ".git").is_some() {
            return true;
        }
        at = tree.parent(a);
    }
    false
}

/// One Cleanup Rule's Suggestions, for the Cleanup tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleGroup {
    pub rule: String,
    pub name: String,
    /// The rule's own Risk Level; items may be higher (see their warnings).
    pub risk: Risk,
    pub why: String,
    pub command: Option<String>,
    /// Size on disk of every item, listed or not.
    pub size: u64,
    pub count: usize,
    /// The largest items, biggest first.
    pub items: Vec<Suggestion>,
    /// Items not listed.
    pub more: usize,
}

/// Suggestions grouped by rule, with what can be freed by Risk Level.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// Biggest first; Don't Touch rules last.
    pub groups: Vec<RuleGroup>,
    /// Deletable by ShiftTree: Safe, and after a warning, Caution.
    pub safe: u64,
    pub caution: u64,
    /// For Windows' or another program's own tool to free.
    pub tools: u64,
    /// Shown only to explain the space.
    pub dont_touch: u64,
}

/// Items smaller than this are counted but not listed one by one.
pub const MIN_LISTED: u64 = 1 << 20;
/// Untouched this long, an item ranks by its full size; changed just now, a quarter.
const STALE_AFTER: u32 = 90 * 86_400;

/// How an item ranks within its rule: its size, weighed by how long since anything in
/// it changed (`now` in Unix seconds). Unknown times count as stale.
fn rank(item: &Suggestion, now: u32) -> u128 {
    let age = item
        .modified
        .map_or(STALE_AFTER, |m| now.saturating_sub(m).min(STALE_AFTER));
    // weight = 1/4 + 3/4 × age / STALE_AFTER, kept in integers.
    u128::from(item.size) * (u128::from(STALE_AFTER) + 3 * u128::from(age))
}

/// Groups Suggestions by rule, listing at most `limit` items per rule (none under
/// [`MIN_LISTED`]), those untouched longest and biggest first (see `rank`).
pub fn summarize(rules: &RuleSet, suggestions: Vec<Suggestion>, limit: usize, now: u32) -> Summary {
    let mut s = Summary::default();
    let mut groups: Vec<RuleGroup> = Vec::new();
    for item in suggestions {
        if item.command.is_some() {
            s.tools += item.size;
        } else {
            match item.risk {
                Risk::Safe => s.safe += item.size,
                Risk::Caution => s.caution += item.size,
                Risk::DontTouch => s.dont_touch += item.size,
            }
        }
        let g = match groups.iter_mut().position(|g| g.rule == item.rule) {
            Some(i) => &mut groups[i],
            None => {
                let rule = rules.get(&item.rule);
                groups.push(RuleGroup {
                    rule: item.rule.clone(),
                    name: rule.map_or_else(|| item.rule.clone(), |r| r.name.clone()),
                    risk: rule.map_or(item.risk, |r| r.risk),
                    why: item.why.clone(),
                    command: item.command.clone(),
                    size: 0,
                    count: 0,
                    items: Vec::new(),
                    more: 0,
                });
                let last = groups.len() - 1;
                &mut groups[last]
            }
        };
        g.size += item.size;
        g.count += 1;
        g.items.push(item);
    }
    for g in &mut groups {
        g.items.retain(|i| i.size >= MIN_LISTED);
        g.items.sort_by_key(|i| std::cmp::Reverse(rank(i, now)));
        g.items.truncate(limit);
        g.more = g.count - g.items.len();
    }
    groups.sort_by(|a, b| {
        (a.risk == Risk::DontTouch)
            .cmp(&(b.risk == Risk::DontTouch))
            .then(b.size.cmp(&a.size))
            .then(a.name.cmp(&b.name))
    });
    s.groups = groups;
    s
}

/// What the user ticked in the Cleanup tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picks {
    /// Whole rules ticked: their Safe items.
    pub rules: Vec<String>,
    /// Single items ticked (Caution items need this).
    pub add: Vec<EntryId>,
    /// Items unticked inside a ticked rule.
    pub remove: Vec<EntryId>,
}

/// The items ShiftTree would delete for these ticks, biggest first, each once. Items
/// for a tool to free and Don't Touch items are never among them.
pub fn picked<'a>(suggestions: &'a [Suggestion], picks: &Picks) -> Vec<&'a Suggestion> {
    let mut out: Vec<&Suggestion> = suggestions
        .iter()
        .filter(|s| s.command.is_none() && s.risk != Risk::DontTouch)
        .filter(|s| !picks.remove.contains(&s.entry))
        .filter(|s| {
            picks.add.contains(&s.entry) || (s.risk == Risk::Safe && picks.rules.contains(&s.rule))
        })
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.size));
    out.dedup_by_key(|s| s.entry);
    out
}

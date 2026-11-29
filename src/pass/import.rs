//! `ins pass import-firefox`: import logins exported from Firefox
//! (`about:logins` → ⋯ → Export passwords) into the password store.
//!
//! Entries use the same name and format as `ins pass add`:
//! `host/login` containing `password`, `login:` and `url:` lines.
//! Nothing is ever overwritten and passwords are never printed.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use super::entry_fields::{CleanUrl, build_password_entry, clean_url, suggested_entry_name};
use super::names::sanitize_entry_name;
use super::operations::{entry_exists, insert_entry_without_hooks};
use super::pass_cli::run_stdout;

/// One login from the Firefox CSV export.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FirefoxLogin {
    url: String,
    username: String,
    password: String,
    /// `timePasswordChanged` in ms since the epoch (0 when unknown).
    changed: u64,
}

/// A login that passed validation, with its target entry name.
#[derive(Debug, Clone)]
struct Candidate {
    base_name: String,
    origin: String,
    login: Option<String>,
    password: String,
    changed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    /// Store a new entry. `base` is the plain `host/login` name; when it
    /// differs from `name`, this is an extra password for the same login.
    Create {
        name: String,
        base: String,
        body: String,
    },
    /// Same password already stored under `name`.
    AlreadyStored { name: String },
    /// The same site/login appeared more than once with this exact password.
    Duplicate { name: String },
    /// Not imported, with a reason (never contains the password).
    Skipped { label: String, reason: String },
}

pub(super) fn import_firefox(path: &Path, dry_run: bool) -> Result<()> {
    let text =
        fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let logins = parse_firefox_csv(&text)?;
    println!("Read {} logins from {}", logins.len(), path.display());

    let (candidates, mut actions) = prepare(logins);
    let mut lookup = |name: &str| -> Result<Option<String>> {
        if !entry_exists(name)? {
            return Ok(None);
        }
        let output = run_stdout(["show", name])?;
        Ok(Some(
            String::from_utf8_lossy(&output)
                .lines()
                .next()
                .unwrap_or_default()
                .to_string(),
        ))
    };
    actions.extend(assign_names(candidates, &mut lookup)?);

    for action in &actions {
        match action {
            Action::Create { name, body, .. } => {
                if !dry_run {
                    insert_entry_without_hooks(name, body.as_bytes())?;
                }
                println!("  + {name}");
            }
            Action::AlreadyStored { name } => println!("  = {name} (already in store)"),
            Action::Duplicate { name } => println!("  = {name} (exact duplicate, skipped)"),
            Action::Skipped { label, reason } => println!("  - {label} (skipped: {reason})"),
        }
    }

    let report = Report::from_actions(&actions);
    print!("{}", report.render(dry_run));

    if !dry_run && report.created > 0 {
        sync_store();
    }
    Ok(())
}

/// Counts and conflict groups shown at the bottom of an import.
#[derive(Debug, Default, PartialEq, Eq)]
struct Report {
    created: usize,
    already_stored: usize,
    /// Entry name -> number of extra identical copies that were dropped.
    exact_duplicates: BTreeMap<String, usize>,
    /// Plain name -> extra names holding a different password for the same
    /// website and login.
    conflicts: BTreeMap<String, Vec<String>>,
    /// Reason -> labels (site or address) of skipped logins.
    skipped: BTreeMap<String, Vec<String>>,
}

impl Report {
    fn from_actions(actions: &[Action]) -> Self {
        let mut report = Report::default();
        for action in actions {
            match action {
                Action::Create { name, base, .. } => {
                    report.created += 1;
                    if name != base {
                        report
                            .conflicts
                            .entry(base.clone())
                            .or_default()
                            .push(name.clone());
                    }
                }
                Action::AlreadyStored { .. } => report.already_stored += 1,
                Action::Duplicate { name } => {
                    *report.exact_duplicates.entry(name.clone()).or_default() += 1;
                }
                Action::Skipped { label, reason } => {
                    report
                        .skipped
                        .entry(reason.clone())
                        .or_default()
                        .push(label.clone());
                }
            }
        }
        report
    }

    fn render(&self, dry_run: bool) -> String {
        let mut out = String::from("\n========== Import summary ==========\n");
        let verb = if dry_run { "Would create" } else { "Created" };
        out.push_str(&format!("{verb:<44}{}\n", self.created));
        out.push_str(&format!(
            "{:<44}{}\n",
            "Already in store (same password)", self.already_stored
        ));
        let duplicates: usize = self.exact_duplicates.values().sum();
        out.push_str(&format!(
            "{:<44}{duplicates}\n",
            "Exact duplicates (stored once)"
        ));
        for (name, extra) in &self.exact_duplicates {
            out.push_str(&format!("    {name}  ({} copies in export)\n", extra + 1));
        }
        let extra: usize = self.conflicts.values().map(Vec::len).sum();
        out.push_str(&format!(
            "{:<44}{}\n",
            "SAME website + login, DIFFERENT password",
            self.conflicts.len()
        ));
        let skipped: usize = self.skipped.values().map(Vec::len).sum();
        out.push_str(&format!("{:<44}{skipped}\n", "Skipped (not imported)"));
        for (reason, labels) in &self.skipped {
            out.push_str(&format!("    {reason}: {}\n", labels.join(", ")));
        }

        if self.conflicts.is_empty() {
            out.push_str("\nNo website + login has more than one password.\n");
        } else {
            out.push_str(&format!(
                "\n{} website + login combinations have more than one password \
                 ({extra} extra entries). The most recently changed password has the plain \
                 name; the older ones got ~2, ~3, ... Check and remove the outdated ones:\n",
                self.conflicts.len()
            ));
            for (base, extras) in &self.conflicts {
                out.push_str(&format!("    {base}  (newest)\n"));
                for name in extras {
                    out.push_str(&format!("    {name}\n"));
                }
                out.push('\n');
            }
            out.push_str("  pass show <name> | head -1     # see a password\n");
            out.push_str("  pass rm <name>                 # remove an outdated one\n");
        }
        if dry_run {
            out.push_str("\nDry run: nothing was written.\n");
        }
        out
    }
}

/// Push once at the end (per-entry hooks were disabled during the import).
fn sync_store() {
    let result = Command::new("pass-sync").status().or_else(|_| {
        Command::new(
            dirs::home_dir()
                .unwrap_or_default()
                .join(".local/bin/pass-sync"),
        )
        .status()
    });
    match result {
        Ok(status) if status.success() => {
            println!("\nRan pass-sync (pushes to the git remote if one is set up).")
        }
        _ => println!("\nRun `pass git push` to upload the new entries."),
    }
}

/// Validate logins, group them by entry name and drop identical duplicates.
/// Returns the candidates (newest password first per name) and skip actions.
fn prepare(logins: Vec<FirefoxLogin>) -> (Vec<Vec<Candidate>>, Vec<Action>) {
    let mut skipped = Vec::new();
    let mut groups: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();

    for login in logins {
        // Non-web logins (Firefox account, Android apps, `http://nas:5000`)
        // are imported too, named after their address.
        let url = clean_url(&login.url).unwrap_or_else(|| other_location(&login.url));
        if login.password.is_empty() {
            skipped.push(Action::Skipped {
                label: url.host.clone(),
                reason: "empty password".into(),
            });
            continue;
        }
        if login.password.contains('\n') || login.password.contains('\r') {
            skipped.push(Action::Skipped {
                label: url.host.clone(),
                reason: "password contains a line break".into(),
            });
            continue;
        }

        let login_name = Some(login.username.trim().to_string()).filter(|l| !l.is_empty());
        let Ok(base_name) =
            sanitize_entry_name(&suggested_entry_name(&url.host, login_name.as_deref()))
        else {
            skipped.push(Action::Skipped {
                label: url.host.clone(),
                reason: "login cannot be used in an entry name".into(),
            });
            continue;
        };

        // Group case-insensitively: `Me@x.org` and `me@x.org` on the same
        // site are the same login.
        groups
            .entry(base_name.to_lowercase())
            .or_default()
            .push(Candidate {
                base_name,
                origin: url.origin,
                login: login_name,
                password: login.password,
                changed: login.changed,
            });
    }

    let mut result = Vec::new();
    for (_, mut group) in groups {
        group.sort_by_key(|a| std::cmp::Reverse(a.changed));
        // The newest login's spelling becomes the entry name for the group.
        let base_name = group[0].base_name.clone();
        for candidate in &mut group {
            candidate.base_name = base_name.clone();
        }
        let mut seen = HashSet::new();
        let mut unique = Vec::new();
        for candidate in group {
            if seen.insert(candidate.password.clone()) {
                unique.push(candidate);
            } else {
                skipped.push(Action::Duplicate {
                    name: candidate.base_name,
                });
            }
        }
        result.push(unique);
    }
    (result, skipped)
}

/// Name and address for a login whose URL is not a normal website, e.g.
/// `chrome://FirefoxAccounts` -> `FirefoxAccounts`, `http://nas:5000/` ->
/// `nas`, `android://HASH@com.example.app/` -> `com.example.app`. The
/// original address is kept for the `url:` line.
fn other_location(raw: &str) -> CleanUrl {
    let raw = raw.trim();
    let rest = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit('@').next().unwrap_or_default();
    let host = authority.split(':').next().unwrap_or_default();

    let name: String = host
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_matches(|c| c == '-' || c == '.');
    let name = name.strip_prefix("www.").unwrap_or(name);
    let name = if name.is_empty() || name.contains("..") {
        "imported-login".to_string()
    } else {
        name.to_string()
    };

    CleanUrl {
        origin: raw.to_string(),
        host: name,
    }
}

/// Pick a free entry name for every candidate. `lookup` returns the password
/// line of an existing store entry, or `None` when the name is free.
fn assign_names(
    groups: Vec<Vec<Candidate>>,
    lookup: &mut dyn FnMut(&str) -> Result<Option<String>>,
) -> Result<Vec<Action>> {
    let mut actions = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();

    for group in groups {
        for candidate in group {
            let mut suffix = 1usize;
            loop {
                let name = if suffix == 1 {
                    candidate.base_name.clone()
                } else {
                    format!("{}~{suffix}", candidate.base_name)
                };
                suffix += 1;
                if taken.contains(&name) {
                    continue;
                }
                match lookup(&name)? {
                    Some(existing) if existing == candidate.password => {
                        taken.insert(name.clone());
                        actions.push(Action::AlreadyStored { name });
                        break;
                    }
                    Some(_) => continue,
                    None => {
                        taken.insert(name.clone());
                        let body = build_password_entry(
                            &candidate.password,
                            candidate.login.as_deref(),
                            Some(&candidate.origin),
                        );
                        actions.push(Action::Create {
                            name,
                            base: candidate.base_name.clone(),
                            body,
                        });
                        break;
                    }
                }
            }
        }
    }
    Ok(actions)
}

/// Parse the Firefox export, mapping columns by header name.
fn parse_firefox_csv(text: &str) -> Result<Vec<FirefoxLogin>> {
    let mut rows = parse_csv(text)?.into_iter();
    let header = rows.next().context("The CSV file is empty")?;
    let column = |name: &str| header.iter().position(|h| h.trim() == name);
    let (Some(url_col), Some(user_col), Some(pass_col)) =
        (column("url"), column("username"), column("password"))
    else {
        bail!("Not a Firefox password export (expected url, username and password columns)");
    };
    let changed_col = column("timePasswordChanged");

    let mut logins = Vec::new();
    for (index, row) in rows.enumerate() {
        if row.iter().all(|field| field.is_empty()) {
            continue;
        }
        let field = |col: usize| row.get(col).cloned().unwrap_or_default();
        if row.len() <= pass_col {
            // Row number only: the row itself may contain a password.
            bail!("Row {} of the CSV has too few columns", index + 2);
        }
        logins.push(FirefoxLogin {
            url: field(url_col),
            username: field(user_col),
            password: field(pass_col),
            changed: changed_col
                .and_then(|col| field(col).trim().parse().ok())
                .unwrap_or(0),
        });
    }
    Ok(logins)
}

/// Minimal RFC 4180 CSV parser: quoted fields, `""` escapes, commas and line
/// breaks inside quotes, LF or CRLF line endings.
fn parse_csv(text: &str) -> Result<Vec<Vec<String>>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => in_quotes = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' => in_quotes = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(c),
        }
    }
    if in_quotes {
        bail!("The CSV file ends inside a quoted field");
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const HEADER: &str = "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\n";

    fn row(url: &str, user: &str, pass: &str, changed: u64) -> String {
        format!("\"{url}\",\"{user}\",\"{pass}\",,\"\",\"{{x}}\",\"1\",\"1\",\"{changed}\"\n")
    }

    fn run(csv: &str, store: &HashMap<String, String>) -> Vec<Action> {
        let (groups, mut actions) = prepare(parse_firefox_csv(csv).unwrap());
        let mut lookup = |name: &str| Ok(store.get(name).cloned());
        actions.extend(assign_names(groups, &mut lookup).unwrap());
        actions
    }

    fn created(actions: &[Action]) -> Vec<(&str, &str)> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::Create { name, body, .. } => Some((name.as_str(), body.as_str())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn csv_parser_handles_quotes_commas_and_crlf() {
        let rows = parse_csv("a,\"b,c\",\"say \"\"hi\"\"\"\r\nx,,\"multi\nline\"\r\n").unwrap();
        assert_eq!(
            rows,
            vec![vec!["a", "b,c", "say \"hi\""], vec!["x", "", "multi\nline"],]
        );
        assert!(parse_csv("a,\"unterminated").is_err());
    }

    #[test]
    fn imports_in_the_same_format_as_ins_pass_add() {
        let csv = format!(
            "{HEADER}{}",
            row("https://www.github.com", "me@x.org", "p,w\"\"1", 5)
        );
        let actions = run(&csv, &HashMap::new());
        assert_eq!(
            created(&actions),
            [(
                "github.com/me@x.org",
                "p,w\"1\nlogin: me@x.org\nurl: https://github.com"
            )]
        );
    }

    #[test]
    fn identical_duplicates_are_stored_once() {
        let csv = format!(
            "{HEADER}{}{}",
            row("https://github.com", "me", "same", 1),
            row("http://github.com/login", "me", "same", 2)
        );
        let actions = run(&csv, &HashMap::new());
        assert_eq!(created(&actions).len(), 1);
        assert!(actions.contains(&Action::Duplicate {
            name: "github.com/me".into()
        }));
    }

    #[test]
    fn different_passwords_for_same_login_keep_newest_as_main_name() {
        let csv = format!(
            "{HEADER}{}{}",
            row("https://github.com", "me", "old", 1),
            row("https://github.com", "me", "new", 9)
        );
        let names = created(&run(&csv, &HashMap::new()))
            .into_iter()
            .map(|(name, body)| (name.to_string(), body.lines().next().unwrap().to_string()))
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                ("github.com/me".to_string(), "new".to_string()),
                ("github.com/me~2".to_string(), "old".to_string()),
            ]
        );
    }

    #[test]
    fn existing_entries_are_never_overwritten_and_reruns_are_idempotent() {
        let csv = format!(
            "{HEADER}{}{}",
            row("https://a.org", "me", "same", 1),
            row("https://b.org", "me", "new", 1)
        );
        let store = HashMap::from([
            ("a.org/me".to_string(), "same".to_string()),
            ("b.org/me".to_string(), "other".to_string()),
        ]);
        let actions = run(&csv, &store);
        assert!(actions.contains(&Action::AlreadyStored {
            name: "a.org/me".into()
        }));
        assert_eq!(created(&actions)[0].0, "b.org/me~2");
    }

    #[test]
    fn imports_non_website_logins_named_after_their_address() {
        let csv = format!(
            "{HEADER}{}{}{}",
            row("chrome://FirefoxAccounts", "me@x.org", "s1", 1),
            row("http://nas:5000/login", "admin", "s2", 1),
            row("android://AbC123==@com.example.app/", "me", "s3", 1)
        );
        let actions = run(&csv, &HashMap::new());
        assert_eq!(
            created(&actions),
            [
                (
                    "com.example.app/me",
                    "s3\nlogin: me\nurl: android://AbC123==@com.example.app/"
                ),
                (
                    "FirefoxAccounts/me@x.org",
                    "s1\nlogin: me@x.org\nurl: chrome://FirefoxAccounts"
                ),
                ("nas/admin", "s2\nlogin: admin\nurl: http://nas:5000/login"),
            ]
        );
    }

    #[test]
    fn other_location_falls_back_to_a_safe_name() {
        assert_eq!(other_location("").host, "imported-login");
        assert_eq!(other_location("weird value ../x").host, "weird-value");
    }

    #[test]
    fn skips_empty_passwords_without_leaking_passwords() {
        let csv = format!(
            "{HEADER}{}{}",
            row("https://c.org", "me", "", 1),
            row("https://d.org", "me", "secret1", 1)
        );
        let actions = run(&csv, &HashMap::new());
        let report = Report::from_actions(&actions);
        assert_eq!(
            report.skipped.get("empty password"),
            Some(&vec!["c.org".to_string()])
        );
        assert!(!report.render(true).contains("secret1"));
    }

    #[test]
    fn login_case_does_not_split_the_same_account() {
        let csv = format!(
            "{HEADER}{}{}",
            row("https://github.com", "Me@X.org", "new", 9),
            row("https://github.com", "me@x.org", "old", 1)
        );
        let names: Vec<String> = created(&run(&csv, &HashMap::new()))
            .into_iter()
            .map(|(name, _)| name.to_string())
            .collect();
        assert_eq!(names, ["github.com/Me@X.org", "github.com/Me@X.org~2"]);
    }

    #[test]
    fn summary_counts_conflicts_duplicates_and_skips() {
        let csv = format!(
            "{HEADER}{}{}{}{}{}",
            row("https://github.com", "me", "new", 9),
            row("https://github.com", "me", "old", 1),
            row("https://a.org", "me", "same", 1),
            row("http://a.org", "me", "same", 2),
            row("https://e.org", "me", "", 1)
        );
        let report = Report::from_actions(&run(&csv, &HashMap::new()));
        assert_eq!(report.created, 3);
        assert!(report.render(true).contains("empty password: e.org"));
        assert_eq!(
            report.exact_duplicates,
            BTreeMap::from([("a.org/me".to_string(), 1)])
        );
        assert!(
            report
                .render(true)
                .contains("    a.org/me  (2 copies in export)")
        );
        assert_eq!(
            report.conflicts,
            BTreeMap::from([(
                "github.com/me".to_string(),
                vec!["github.com/me~2".to_string()]
            )])
        );

        let text = report.render(true);
        assert!(text.lines().any(|line| {
            line.starts_with("SAME website + login, DIFFERENT password") && line.ends_with(" 1")
        }));
        assert!(text.contains("github.com/me  (newest)\n    github.com/me~2"));
    }

    #[test]
    fn summary_says_so_when_there_are_no_conflicts() {
        let text = Report::default().render(false);
        assert!(text.contains("No website + login has more than one password."));
    }

    #[test]
    fn rejects_files_that_are_not_firefox_exports() {
        assert!(parse_firefox_csv("name,value\na,b\n").is_err());
    }
}

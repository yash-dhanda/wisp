//! Userscripts, Violentmonkey style: read the `==UserScript==` block, decide which pages a script
//! belongs on, keep the scripts on disk for the whole app, and build the one script a profile's
//! pages run (see `userscripts.js`). Portable, std only.
//!
//! Where things are decided: the page. A profile's init script is fixed when its webview is made,
//! so it cannot know the address of the page it will run on; the wrapper carries every rule of
//! the profile's enabled scripts and checks `location` itself. `Rules::matches` is the same
//! decision in Rust, for the sidebar's "runs on this page" mark and for the tests; it cannot
//! evaluate a `/regex/` rule (there is no regex engine in std) and counts those as not matching.
//!
//! Scripts are untrusted text: they are shown with `textContent`, embedded in the wrapper only
//! through `js_string`, and never run by wisp itself.

use crate::network;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

/// The folder (inside wisp's profiles folder, dot-named so it is not a profile) holding the scripts.
pub const FOLDER: &str = ".scripts";
const INDEX: &str = "index";
/// Limits, so a hostile or mistaken script cannot fill the disk or the page.
pub const MAX_SOURCE: usize = 6 * 1024 * 1024;
pub const MAX_REQUIRE_TOTAL: usize = 6 * 1024 * 1024;
const MAX_SCRIPTS: usize = 500;
/// What a script finds by name. `userscripts.js` has each of them.
const NAMES: [&str; 24] = [
    "unsafeWindow", "GM_info", "GM_addStyle", "GM_getValue", "GM_setValue", "GM_deleteValue", "GM_listValues", "GM_getValues", "GM_setValues",
    "GM_deleteValues", "GM_openInTab", "GM_setClipboard", "GM_registerMenuCommand", "GM_unregisterMenuCommand", "GM_log", "GM_notification",
    "GM_xmlhttpRequest", "GM_addValueChangeListener", "GM_removeValueChangeListener", "GM_getResourceText", "GM_getResourceURL", "GM_addElement",
    "GM_download", "GM",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunAt {
    Start,
    End,
    Idle,
}

impl RunAt {
    pub fn word(self) -> &'static str {
        match self {
            RunAt::Start => "document-start",
            RunAt::End => "document-end",
            RunAt::Idle => "document-idle",
        }
    }
}

/// A Chrome match pattern, `scheme://host/path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    /// "*" (http and https), "http" or "https".
    scheme: String,
    /// "*", "*.example.com" or an exact host, lower case.
    host: String,
    /// "" (any port), "*" or digits.
    port: String,
    /// Path and query, `*` the only wildcard.
    path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    Pattern(Pattern),
    /// `@include`/`@exclude` glob: `*` and `?`, any case, against the whole address.
    Glob(String),
    /// `/source/flags`, run by the page.
    Regex(String, String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub include: Vec<Rule>,
    pub exclude: Vec<Rule>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub name: String,
    pub namespace: String,
    pub version: String,
    pub description: String,
    pub matches: Vec<String>,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub run_at: RunAt,
    pub grants: Vec<String>,
    pub no_frames: bool,
    pub requires: Vec<String>,
    /// `@resource name address`: files the script reads by name.
    pub resources: Vec<(String, String)>,
    pub download_url: Option<String>,
    pub update_url: Option<String>,
    /// Things in the block wisp could not use (a bad pattern, an unknown @run-at). Shown at install.
    pub warnings: Vec<String>,
    /// The metadata block as written, handed to the script as `GM_info.scriptMetaStr`.
    pub block: String,
}

fn http_url(u: &str) -> Option<String> {
    let u = u.trim();
    let u = if u.starts_with("//") { format!("https:{u}") } else { u.to_string() };
    let rest = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://"))?;
    (!rest.is_empty() && !rest.starts_with('/') && !u.chars().any(|c| c.is_control() || c == ' ')).then_some(u)
}

/// Read the metadata block of `src`. Fails without a block, or on an @require that is not an
/// http(s) address (the script would run without its library).
pub fn parse(src: &str) -> Result<Meta, String> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut lines = src.lines();
    lines
        .by_ref()
        .find(|l| l.trim_start().strip_prefix("//").is_some_and(|r| r.trim() == "==UserScript=="))
        .ok_or("This is not a userscript: there is no // ==UserScript== block.")?;
    let mut meta = Meta {
        name: String::new(),
        namespace: String::new(),
        version: String::new(),
        description: String::new(),
        matches: vec![],
        includes: vec![],
        excludes: vec![],
        exclude_matches: vec![],
        run_at: RunAt::End,
        grants: vec![],
        no_frames: false,
        requires: vec![],
        resources: vec![],
        download_url: None,
        update_url: None,
        warnings: vec![],
        block: String::new(),
    };
    let mut closed = false;
    let mut block = vec!["// ==UserScript==".to_string()];
    for line in lines {
        let Some(body) = line.trim_start().strip_prefix("//") else { continue };
        let body = body.trim();
        if body == "==/UserScript==" {
            closed = true;
            block.push("// ==/UserScript==".into());
            break;
        }
        block.push(format!("// {body}"));
        let Some(rest) = body.strip_prefix('@') else { continue };
        let (key, value) = match rest.split_once(char::is_whitespace) {
            Some((k, v)) => (k, v.trim()),
            None => (rest, ""),
        };
        let value = value.to_string();
        match key {
            "name" => meta.name = value,
            "namespace" => meta.namespace = value,
            "version" => meta.version = value,
            "description" => meta.description = value,
            "match" if !value.is_empty() => meta.matches.push(value),
            "include" if !value.is_empty() => meta.includes.push(value),
            "exclude" if !value.is_empty() => meta.excludes.push(value),
            "exclude-match" if !value.is_empty() => meta.exclude_matches.push(value),
            "grant" if !value.is_empty() => meta.grants.push(value),
            "noframes" => meta.no_frames = true,
            "run-at" => match value.as_str() {
                "document-start" => meta.run_at = RunAt::Start,
                "document-end" => meta.run_at = RunAt::End,
                "document-idle" => meta.run_at = RunAt::Idle,
                other => meta.warnings.push(format!("@run-at {other} is not supported; document-end is used.")),
            },
            "require" if !value.is_empty() => {
                meta.requires.push(http_url(&value).ok_or_else(|| format!("@require {value} is not an http or https address."))?)
            }
            "resource" => {
                let (name, url) = value.split_once(char::is_whitespace).ok_or_else(|| format!("@resource {value} has no address."))?;
                let url = http_url(url).ok_or_else(|| format!("@resource {value} is not an http or https address."))?;
                meta.resources.push((name.to_string(), url));
            }
            "downloadURL" => meta.download_url = http_url(&value),
            "updateURL" => meta.update_url = http_url(&value),
            _ => {} // @author, @icon, @homepage, @name:fr ... nothing here uses them
        }
    }
    if !closed {
        return Err("The ==UserScript== block is never closed with // ==/UserScript==.".into());
    }
    if meta.name.is_empty() {
        meta.name = "Unnamed script".into();
    }
    meta.block = block.join("\n");
    let (_, warnings) = meta.rules();
    meta.warnings.extend(warnings);
    if meta.matches.is_empty() && meta.includes.is_empty() {
        meta.warnings.push("It has no @match or @include, so it will never run on a page.".into());
    }
    Ok(meta)
}

impl Meta {
    /// What a user should know before installing it, beside the warnings.
    pub fn notes(&self) -> Vec<String> {
        let plain = |g: &String| g.replacen("GM.", "GM_", 1).to_ascii_lowercase();
        let known = |g: &String| matches!(g.as_str(), "none" | "window.close" | "window.focus") || NAMES.iter().any(|n| n.eq_ignore_ascii_case(&plain(g)));
        let mut notes: Vec<String> = vec![];
        let missing: BTreeSet<&str> = self.grants.iter().filter(|g| !known(g)).map(String::as_str).collect();
        if !missing.is_empty() {
            notes.push(format!("wisp does not have {}. What needs it in this script will not work.", missing.into_iter().collect::<Vec<_>>().join(", ")));
        }
        if self.grants.iter().any(|g| plain(g) == "gm_xmlhttprequest") {
            notes.push("It can ask other sites only for what they let any page read, so parts that need more may not work.".into());
        }
        notes
    }

    /// The addresses of all it needs, the @require files first.
    pub fn files(&self) -> Vec<String> {
        self.requires.iter().chain(self.resources.iter().map(|(_, url)| url)).cloned().collect()
    }

    /// The compiled rules, and a warning for each one that could not be read.
    pub fn rules(&self) -> (Rules, Vec<String>) {
        let mut warnings = vec![];
        let mut rules = Rules::default();
        let mut pattern = |text: &String, to: &mut Vec<Rule>, tag: &str| match parse_pattern(text) {
            Ok(p) => to.push(Rule::Pattern(p)),
            Err(why) => warnings.push(format!("{tag} {text}: {why}")),
        };
        for m in &self.matches {
            pattern(m, &mut rules.include, "@match");
        }
        for m in &self.exclude_matches {
            pattern(m, &mut rules.exclude, "@exclude-match");
        }
        for (list, to) in [(&self.includes, &mut rules.include), (&self.excludes, &mut rules.exclude)] {
            to.extend(list.iter().map(|g| glob_or_regex(g)));
        }
        (rules, warnings)
    }
}

/// `@include` / `@exclude` value: `/source/flags` is a regular expression, anything else a glob.
fn glob_or_regex(text: &str) -> Rule {
    let t = text.trim();
    if let Some(body) = t.strip_prefix('/')
        && let Some(end) = body.rfind('/')
        && end > 0
    {
        let (src, flags) = (&body[..end], &body[end + 1..]);
        if flags.chars().all(|c| "imsuv".contains(c)) {
            return Rule::Regex(src.to_string(), flags.to_string());
        }
    }
    Rule::Glob(t.to_string())
}

/// Chrome match pattern: `<all_urls>` or `scheme://host/path`. Scheme `*`, `http` or `https`;
/// host `*`, `*.domain` or a name (a `:port` may follow, which Chrome does not allow but
/// Violentmonkey does); the path starts with `/` and `*` matches anything.
pub fn parse_pattern(text: &str) -> Result<Pattern, String> {
    let t = text.trim();
    if t == "<all_urls>" {
        return Ok(Pattern { scheme: "*".into(), host: "*".into(), port: String::new(), path: "/*".into() });
    }
    let (scheme, rest) = t.split_once("://").ok_or("it has no scheme://")?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "*" | "http" | "https") {
        return Err(format!("the scheme {scheme} is not supported (http, https or *)"));
    }
    let slash = rest.find('/').ok_or("it has no path (end it with /*)")?;
    let (authority, path) = rest.split_at(slash);
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if p == "*" || (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) => (h, p),
        _ => (authority, ""),
    };
    let host = host.to_ascii_lowercase();
    let wild = host.matches('*').count();
    let ok = !host.is_empty()
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'*' | b'.' | b'-' | b'_' | b'[' | b']' | b':'))
        && (wild == 0 || (host == "*") || (wild == 1 && host.starts_with("*.") && host.len() > 2));
    if !ok {
        return Err(format!("the host {host:?} is not valid (use *, *.example.com or a name)"));
    }
    Ok(Pattern { scheme, host, port: port.to_string(), path: path.to_string() })
}

/// `*` (and with `any_char`, `?`) wildcards over `pat`, optionally ignoring case.
fn wild(pat: &str, text: &str, any_char: bool, fold: bool) -> bool {
    let f = |c: char| if fold { c.to_lowercase().next().unwrap_or(c) } else { c };
    let (p, t): (Vec<char>, Vec<char>) = (pat.chars().map(f).collect(), text.chars().map(f).collect());
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if pi < p.len() && ((any_char && p[pi] == '?') || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// An http(s) address taken apart: (scheme, host, port, path and query), no fragment.
fn split_url(url: &str) -> Option<(String, String, String, String)> {
    let url = url.split('#').next()?;
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let authority = authority.rsplit('@').next()?;
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !authority.ends_with(']') && p.bytes().all(|b| b.is_ascii_digit()) => (h, p.to_string()),
        _ => (authority, String::new()),
    };
    let port = if port.is_empty() { if scheme == "https" { "443" } else { "80" }.to_string() } else { port };
    let path = if tail.starts_with('/') { tail.to_string() } else { format!("/{tail}") };
    Some((scheme, host.to_ascii_lowercase(), port, path))
}

impl Pattern {
    pub fn matches(&self, url: &str) -> bool {
        let Some((scheme, host, port, path)) = split_url(url) else { return false };
        let scheme_ok = if self.scheme == "*" { scheme == "http" || scheme == "https" } else { self.scheme == scheme };
        let host_ok = match self.host.strip_prefix("*.") {
            _ if self.host == "*" => true,
            Some(domain) => host == domain || host.ends_with(&format!(".{domain}")),
            None => host == self.host,
        };
        let port_ok = self.port.is_empty() || self.port == "*" || self.port == port;
        scheme_ok && host_ok && port_ok && wild(&self.path, &path, false, false)
    }

    /// The page-side form: `["m",scheme,host,port,pathRegex]`.
    fn js(&self) -> String {
        let path = format!("^{}$", self.path.chars().map(|c| if c == '*' { "[\\s\\S]*".to_string() } else { regex_escape(c) }).collect::<String>());
        format!("[\"m\",{},{},{},{}]", js_string(&self.scheme), js_string(&self.host), js_string(&self.port), js_string(&path))
    }
}

fn regex_escape(c: char) -> String {
    if "\\^$.|?*+()[]{}/-".contains(c) { format!("\\{c}") } else { c.to_string() }
}

impl Rule {
    fn matches(&self, url: &str) -> bool {
        match self {
            Rule::Pattern(p) => p.matches(url),
            Rule::Glob(g) => wild(g, url, true, true),
            Rule::Regex(..) => false, // only the page can run a regular expression
        }
    }

    fn js(&self) -> String {
        match self {
            Rule::Pattern(p) => p.js(),
            Rule::Glob(g) => {
                let re: String = g.chars().map(|c| match c {
                    '*' => ".*".to_string(),
                    '?' => ".".to_string(),
                    c => regex_escape(c),
                }).collect();
                format!("[\"g\",{}]", js_string(&format!("^{re}$")))
            }
            Rule::Regex(src, flags) => format!("[\"r\",{},{}]", js_string(src), js_string(flags)),
        }
    }
}

impl Rules {
    /// Whether the script belongs on `url`: some include matches and no exclude does (an exclude
    /// always wins). Regex rules are not evaluated here, see the module docs.
    pub fn matches(&self, url: &str) -> bool {
        self.include.iter().any(|r| r.matches(url)) && !self.exclude.iter().any(|r| r.matches(url))
    }
}

/// `s` as a JavaScript string literal that is also safe inside any script text: quotes,
/// backslashes, control characters and the two line separators are escaped.
pub fn js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f || c == '\u{2028}' || c == '\u{2029}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn js_list(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|s| js_string(s)).collect::<Vec<_>>().join(","))
}

/// An installed script.
#[derive(Clone, Debug)]
pub struct Installed {
    pub id: String,
    pub meta: Meta,
    pub source: String,
    /// The @require files, one after the other.
    pub require: String,
    /// The @resource files, from `resources_js`; empty for none.
    pub resources: String,
    pub enabled: bool,
    /// Profiles this script is switched off for.
    pub off: BTreeSet<String>,
}

/// The @resource files as the JavaScript list the page gets: (name, type, base64).
pub fn resources_js(files: &[(String, String, String)]) -> String {
    let one = |(name, kind, data): &(String, String, String)| js_list(&[name.clone(), kind.clone(), data.clone()]);
    if files.is_empty() { String::new() } else { format!("[{}]", files.iter().map(one).collect::<Vec<_>>().join(",")) }
}

/// A script with its @require files, as one text: what the page runs, and what the sidebar checks for syntax errors.
pub fn joined(require: &str, source: &str) -> String {
    format!("{require}\n;{source}")
}

/// Whether `url` is an http(s) address whose path ends in `.user.js`: a script to install.
pub fn is_install_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let path = rest.split(['?', '#']).next().unwrap_or("");
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) && path.contains('/') && path.to_ascii_lowercase().ends_with(".user.js")
}

/// A script's id: 16 hex digits made from its namespace and name (FNV-1a), so installing the
/// same script again replaces it, and the id is safe in a file name.
pub fn id_for(meta: &Meta) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in meta.namespace.bytes().chain(*b"\n").chain(meta.name.bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Every installed script, kept in step with the `.scripts` folder.
pub struct Library {
    dir: PathBuf,
    pub scripts: Vec<Installed>,
    /// Lines of the index whose script is there and could not be read: they stay in it.
    unread: Vec<String>,
    /// The index itself could not be read: it is not written over.
    closed: bool,
}

impl Library {
    /// Read the folder: the index says which scripts exist and how they are switched; a script
    /// whose file is missing or damaged is dropped.
    pub fn open(dir: &Path) -> Library {
        let (mut scripts, mut unread) = (Vec::new(), Vec::new());
        let index = network::text_kept(&dir.join(INDEX));
        let closed = index.is_err();
        for line in index.ok().flatten().unwrap_or_default().lines() {
            let mut cols = line.split('\t');
            let (Some(id), Some(on)) = (cols.next(), cols.next()) else { continue };
            if !valid_id(id) || scripts.iter().any(|s: &Installed| s.id == id) {
                continue;
            }
            let off = cols.next().unwrap_or("").split(',').filter(|n| !n.is_empty()).map(String::from).collect();
            let file = |ext: &str| network::text_kept(&dir.join(format!("{id}.{ext}")));
            let (source, require, resources) = match (file("user.js"), file("req.js"), file("res.js")) {
                (Ok(Some(source)), Ok(require), Ok(resources)) => (source, require.unwrap_or_default(), resources.unwrap_or_default()),
                (Ok(None), ..) => continue,
                _ => {
                    unread.push(line.to_string());
                    continue;
                }
            };
            let Ok(meta) = parse(&source) else { continue };
            scripts.push(Installed { id: id.to_string(), meta, source, require, resources, enabled: on == "1", off });
        }
        scripts.truncate(MAX_SCRIPTS);
        Library { dir: dir.to_path_buf(), scripts, unread, closed }
    }

    fn save_index(&self) -> Result<(), String> {
        if self.closed {
            return Err("wisp could not read its list of scripts when it started. Quit wisp and open it again.".into());
        }
        let listed = |line: &&String| !self.scripts.iter().any(|s| line.starts_with(&s.id));
        let text: String = self
            .scripts
            .iter()
            .map(|s| format!("{}\t{}\t{}\n", s.id, u8::from(s.enabled), s.off.iter().cloned().collect::<Vec<_>>().join(",")))
            .chain(self.unread.iter().filter(listed).map(|line| format!("{line}\n")))
            .collect();
        write_file(&self.dir.join(INDEX), &text)
    }

    pub fn get(&self, id: &str) -> Option<&Installed> {
        self.scripts.iter().find(|s| s.id == id)
    }

    /// Install `source` with its already-fetched `require` text and `resources_js`, or replace the script with the
    /// same name and namespace (keeping its on/off switches). Returns its id.
    pub fn install(&mut self, source: &str, require: &str, resources: &str) -> Result<String, String> {
        if source.len() > MAX_SOURCE || require.len() > MAX_REQUIRE_TOTAL || resources.len() > MAX_REQUIRE_TOTAL * 3 / 2 {
            return Err("That script is too big.".into());
        }
        let meta = parse(source)?;
        let id = id_for(&meta);
        let old = self.scripts.iter().position(|s| s.id == id);
        if old.is_none() && self.scripts.len() >= MAX_SCRIPTS {
            return Err("There are too many scripts installed.".into());
        }
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        write_file(&self.dir.join(format!("{id}.user.js")), source)?;
        for (ext, text) in [("req.js", require), ("res.js", resources)] {
            let file = self.dir.join(format!("{id}.{ext}"));
            if text.is_empty() {
                let _ = fs::remove_file(&file);
            } else {
                write_file(&file, text)?;
            }
        }
        let (enabled, off) = old.map_or((true, BTreeSet::new()), |i| (self.scripts[i].enabled, self.scripts[i].off.clone()));
        let item = Installed { id: id.clone(), meta, source: source.to_string(), require: require.to_string(), resources: resources.to_string(), enabled, off };
        match old {
            Some(i) => self.scripts[i] = item,
            None => self.scripts.push(item),
        }
        self.save_index()?;
        Ok(id)
    }

    fn edit(&mut self, id: &str, f: impl FnOnce(&mut Installed)) -> Result<(), String> {
        let s = self.scripts.iter_mut().find(|s| s.id == id).ok_or("There is no such script.")?;
        f(s);
        self.save_index()
    }

    pub fn set_enabled(&mut self, id: &str, on: bool) -> Result<(), String> {
        self.edit(id, |s| s.enabled = on)
    }

    pub fn set_off_for(&mut self, id: &str, profile: &str, off: bool) -> Result<(), String> {
        self.edit(id, |s| {
            if off {
                s.off.insert(profile.to_string());
            } else {
                s.off.remove(profile);
            }
        })
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        if !valid_id(id) {
            return Err("There is no such script.".into());
        }
        self.scripts.retain(|s| s.id != id);
        self.save_index()?;
        for ext in ["user.js", "req.js", "res.js"] {
            let _ = fs::remove_file(self.dir.join(format!("{id}.{ext}")));
        }
        Ok(())
    }

    /// A profile was renamed (`to` is Some) or deleted (None): its "off" marks follow or go.
    pub fn profile_changed(&mut self, from: &str, to: Option<&str>) {
        let mut changed = false;
        for s in &mut self.scripts {
            if s.off.remove(from) {
                changed = true;
                if let Some(to) = to {
                    s.off.insert(to.to_string());
                }
            }
        }
        if changed {
            let _ = self.save_index();
        }
    }

    /// The script a profile's pages run: every enabled script not switched off for it, or an
    /// empty string when there are none (then nothing is injected at all).
    pub fn page_script(&self, profile: &str) -> String {
        let mine: Vec<&Installed> = self
            .scripts
            .iter()
            .filter(|s| s.enabled && !s.off.contains(profile) && !(s.meta.matches.is_empty() && s.meta.includes.is_empty()))
            .collect();
        build_page_script(&mine)
    }
}

/// Write through a temporary file, so a crash never leaves a half-written file.
fn write_file(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

const RUNTIME: &str = include_str!("userscripts.js");

/// The wrapper: the runtime with these scripts, each in a function of its own with the GM
/// bindings as parameters. That one is in another, or a script with a `const GM_log` of its own would
/// be a syntax error, and with it every script of the profile. Empty for no scripts.
pub fn build_page_script(scripts: &[&Installed]) -> String {
    if scripts.is_empty() {
        return String::new();
    }
    let entries: Vec<String> = scripts
        .iter()
        .map(|s| {
            let m = &s.meta;
            let (rules, _) = m.rules();
            let rules_js = |r: &[Rule]| format!("[{}]", r.iter().map(Rule::js).collect::<Vec<_>>().join(","));
            format!(
                "{{id:{},name:{},ns:{},ver:{},desc:{},runAt:{},noframes:{},grants:{},matches:{},includes:{},excludes:{},excludeMatches:{},meta:{},inc:{},exc:{},\
                 res:{},fn:function({}){{return (function(){{\n{}\n}}).call(this)}}}}",
                js_string(&s.id),
                js_string(&m.name),
                js_string(&m.namespace),
                js_string(&m.version),
                js_string(&m.description),
                js_string(m.run_at.word()),
                m.no_frames,
                js_list(&m.grants),
                js_list(&m.matches),
                js_list(&m.includes),
                js_list(&m.excludes),
                js_list(&m.exclude_matches),
                js_string(&m.block),
                rules_js(&rules.include),
                rules_js(&rules.exclude),
                if s.resources.is_empty() { "[]" } else { &s.resources },
                NAMES.join(","),
                joined(&s.require, &s.source)
            )
        })
        .collect();
    let runtime = RUNTIME.replacen("/*NAMES*/", &NAMES.map(js_string).join(","), 1);
    let (head, tail) = runtime.split_once("/*SCRIPTS*/").expect("userscripts.js has its marker");
    debug_assert!(!tail.contains("/*SCRIPTS*/"), "the marker is there once");
    format!("{head}\n{}\n{tail}", entries.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\u{feff}// ==UserScript==\n// @name        Dark Reader Lite\n// @namespace   https://example.org/x\n// @version     1.2.3\n\
        // @description Makes it dark\n// @name:fr     Lecteur\n// @match       *://*.example.com/*\n// @match       https://other.org/a/*\n\
        // @include     /^https?:\\/\\/regex\\.test\\/.*$/i\n// @include     http://glob.test/*\n// @exclude     *://*.example.com/private/*\n\
        // @exclude-match https://other.org/a/skip*\n// @grant       GM_addStyle\n// @grant       GM_getValue\n// @noframes\n\
        // @require     https://cdn.example.net/lib.js\n// @require     //cdn.example.net/two.js\n// @downloadURL https://example.org/x.user.js\n\
        // @updateURL   https://example.org/x.meta.js\n// ==/UserScript==\nconsole.log(1);\n";

    #[test]
    fn parses_the_metadata_block() {
        let m = parse(SAMPLE).unwrap();
        assert_eq!(m.name, "Dark Reader Lite");
        assert_eq!(m.namespace, "https://example.org/x");
        assert_eq!(m.version, "1.2.3");
        assert_eq!(m.description, "Makes it dark");
        assert_eq!(m.matches, ["*://*.example.com/*", "https://other.org/a/*"]);
        assert_eq!(m.includes.len(), 2);
        assert_eq!(m.excludes, ["*://*.example.com/private/*"]);
        assert_eq!(m.exclude_matches, ["https://other.org/a/skip*"]);
        assert_eq!(m.grants, ["GM_addStyle", "GM_getValue"]);
        assert!(m.no_frames);
        assert_eq!(m.requires, ["https://cdn.example.net/lib.js", "https://cdn.example.net/two.js"]);
        assert_eq!(m.download_url.as_deref(), Some("https://example.org/x.user.js"));
        assert_eq!(m.update_url.as_deref(), Some("https://example.org/x.meta.js"));
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        assert!(m.block.starts_with("// ==UserScript==") && m.block.ends_with("// ==/UserScript=="));
    }

    #[test]
    fn run_at_defaults_to_document_end() {
        let with = |extra: &str| parse(&format!("// ==UserScript==\n// @name a\n// @match *://*/*\n{extra}\n// ==/UserScript==\n")).unwrap();
        assert_eq!(with("").run_at, RunAt::End);
        assert_eq!(with("// @run-at document-start").run_at, RunAt::Start);
        assert_eq!(with("// @run-at document-idle").run_at, RunAt::Idle);
        assert_eq!(with("// @run-at document-end").run_at, RunAt::End);
        let odd = with("// @run-at context-menu");
        assert_eq!(odd.run_at, RunAt::End);
        assert!(odd.warnings.iter().any(|w| w.contains("context-menu")));
    }

    #[test]
    fn refuses_what_is_not_a_script() {
        assert!(parse("console.log(1)").is_err());
        assert!(parse("// ==UserScript==\n// @name a\n").is_err(), "never closed");
        let bad = parse("// ==UserScript==\n// @name a\n// @require file:///etc/passwd\n// ==/UserScript==\n");
        assert!(bad.unwrap_err().contains("@require"));
        let none = parse("// ==UserScript==\n// @name a\n// ==/UserScript==\n").unwrap();
        assert!(none.warnings.iter().any(|w| w.contains("never run")));
        assert_eq!(parse("// ==UserScript==\n// ==/UserScript==\n").unwrap().name, "Unnamed script");
    }

    #[test]
    fn resources_are_read_and_what_wisp_lacks_is_said() {
        let with = |extra: &str| parse(&format!("// ==UserScript==\n// @name a\n// @match *://*/*\n{extra}\n// ==/UserScript==\n"));
        let m = with("// @require https://a.org/lib.js\n// @resource css   //a.org/x.css\n// @resource img http://a.org/i.png").unwrap();
        assert_eq!(m.resources, [("css".to_string(), "https://a.org/x.css".to_string()), ("img".to_string(), "http://a.org/i.png".to_string())]);
        assert_eq!(m.files(), ["https://a.org/lib.js", "https://a.org/x.css", "http://a.org/i.png"]);
        assert!(with("// @resource css").is_err() && with("// @resource css file:///etc/passwd").is_err());
        let notes = |grants: &[&str]| with(&grants.iter().map(|g| format!("// @grant {g}\n")).collect::<String>()).unwrap().notes();
        assert!(notes(&["none", "unsafeWindow", "GM_info", "GM.info", "GM.getResourceUrl", "GM_getResourceURL", "GM.setValue", "window.close"]).is_empty());
        let odd = notes(&["GM_cookie", "GM.webRequest", "GM_getValue"]);
        assert!(odd.len() == 1 && odd[0].contains("GM_cookie") && odd[0].contains("GM.webRequest") && !odd[0].contains("getValue"), "{odd:?}");
        assert!(notes(&["GM_xmlhttpRequest"])[0].contains("other sites") && notes(&["GM.xmlHttpRequest"]).len() == 1);
    }

    #[test]
    fn chrome_match_patterns() {
        let m = |p: &str, u: &str| parse_pattern(p).unwrap().matches(u);
        assert!(m("<all_urls>", "https://anything.org/x?y=1"));
        assert!(m("<all_urls>", "http://localhost:3000/"));
        assert!(!m("<all_urls>", "ftp://a.org/"));
        assert!(!m("<all_urls>", "not a url"));
        // scheme
        assert!(m("*://example.com/*", "http://example.com/"));
        assert!(m("*://example.com/*", "https://example.com/a"));
        assert!(!m("https://example.com/*", "http://example.com/"));
        assert!(m("http://example.com/*", "HTTP://EXAMPLE.com/"));
        // host
        assert!(m("*://*.example.com/*", "https://example.com/"), "*. also matches the bare domain");
        assert!(m("*://*.example.com/*", "https://a.b.example.com/x"));
        assert!(!m("*://*.example.com/*", "https://badexample.com/"));
        assert!(!m("*://*.example.com/*", "https://example.com.evil.org/"));
        assert!(!m("*://example.com/*", "https://www.example.com/"));
        assert!(m("*://*/*", "https://any.thing/"));
        assert!(!m("*://example.com/*", "https://user@evil.org:80@example.com.evil.org/"));
        // path and query
        assert!(m("https://example.com/a/*", "https://example.com/a/b/c"));
        assert!(m("https://example.com/a/*", "https://example.com/a/"));
        assert!(!m("https://example.com/a/*", "https://example.com/a"));
        assert!(!m("https://example.com/a/*", "https://example.com/b/a/"));
        assert!(m("https://example.com/*", "https://example.com"), "no path is /");
        assert!(m("https://example.com/search?q=*", "https://example.com/search?q=rust&x=1"));
        assert!(!m("https://example.com/search?q=*", "https://example.com/search"));
        assert!(m("https://example.com/a/*", "https://example.com/a/b#frag"), "the fragment is ignored");
        assert!(!m("https://example.com/A", "https://example.com/a"), "paths are case sensitive");
        // port
        assert!(m("http://localhost/*", "http://localhost:8080/x"), "no port in the pattern: any port");
        assert!(m("http://localhost:8080/*", "http://localhost:8080/"));
        assert!(!m("http://localhost:8080/*", "http://localhost:9090/"));
        assert!(m("https://example.com:443/*", "https://example.com/"));
        assert!(m("http://localhost:*/*", "http://localhost:1/"));
    }

    #[test]
    fn bad_patterns_are_refused_with_a_reason() {
        for bad in ["", "example.com/*", "https://example.com", "ftp://example.com/*", "file:///*", "https://*.*.com/*", "https://exa*mple.com/*", "https:///*", "*.example.com"] {
            assert!(parse_pattern(bad).is_err(), "{bad}");
        }
        let m = parse("// ==UserScript==\n// @name a\n// @match example.com\n// @match https://ok.org/*\n// ==/UserScript==\n").unwrap();
        assert!(m.warnings.iter().any(|w| w.contains("@match example.com")));
        assert_eq!(m.rules().0.include.len(), 1);
    }

    #[test]
    fn include_globs_and_regexes() {
        let r = |t: &str| glob_or_regex(t);
        assert!(r("http://glob.test/*").matches("http://glob.test/a?b"));
        assert!(r("HTTP://GLOB.TEST/*").matches("http://glob.test/a"), "globs ignore case");
        assert!(r("*example.com/a?c").matches("https://www.example.com/abc"));
        assert!(!r("*example.com/a?c").matches("https://www.example.com/ac"));
        assert!(r("*").matches("https://x.org/"));
        assert!(r("https://x.org/a*b*c").matches("https://x.org/aXXbYYc"));
        assert!(!r("https://x.org/a*b*c").matches("https://x.org/aXXbYY"));
        assert!(r("https://x.org/*#top").matches("https://x.org/p#top"), "globs see the whole address, fragment included");
        assert_eq!(r("/^https?:\\/\\/a\\.b\\/.*$/i"), Rule::Regex("^https?:\\/\\/a\\.b\\/.*$".into(), "i".into()));
        assert_eq!(r("/x/"), Rule::Regex("x".into(), String::new()));
        assert!(matches!(r("/x/g"), Rule::Glob(_)), "g and y are not allowed flags");
        assert!(matches!(r("/usr/bin/*"), Rule::Glob(_)), "a path is not a regex");
        assert!(!r("/x/").matches("https://x.org/"), "regexes belong to the page");
    }

    #[test]
    fn excludes_win_over_includes() {
        let m = parse(SAMPLE).unwrap();
        let (rules, warnings) = m.rules();
        assert!(warnings.is_empty());
        assert!(rules.matches("https://www.example.com/page"));
        assert!(!rules.matches("https://www.example.com/private/x"), "@exclude beats @match");
        assert!(rules.matches("https://other.org/a/b"));
        assert!(!rules.matches("https://other.org/a/skip-this"), "@exclude-match beats @match");
        assert!(rules.matches("http://glob.test/x"));
        assert!(!rules.matches("https://nowhere.org/"));
        let all_but = parse("// ==UserScript==\n// @name a\n// @match <all_urls>\n// @exclude *\n// ==/UserScript==\n").unwrap().rules().0;
        assert!(!all_but.matches("https://x.org/"));
    }

    #[test]
    fn user_js_addresses_are_installs() {
        for yes in ["https://greasyfork.org/scripts/1/code/a.user.js", "http://x.org/a.USER.JS?v=2#h", "https://raw.githubusercontent.com/u/r/main/x.user.js"] {
            assert!(is_install_url(yes), "{yes}");
        }
        for no in ["https://x.org/a.js", "https://x.org/user.js", "https://x.org/a.user.js/more", "ftp://x.org/a.user.js", "file:///a.user.js", "https://x.org", "https://x.org/?f=a.user.js", "javascript:a.user.js"] {
            assert!(!is_install_url(no), "{no}");
        }
    }

    #[test]
    fn js_strings_are_safe_to_embed() {
        assert_eq!(js_string("a\"b\\c\n<\u{2028}\u{7}é"), "\"a\\\"b\\\\c\\n\\u003c\\u2028\\u0007é\"");
    }

    fn temp(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("wisp-us-{tag}-{}-{next}", std::process::id()))
    }

    fn script(name: &str, extra: &str, body: &str) -> String {
        format!("// ==UserScript==\n// @name {name}\n// @namespace t\n{extra}\n// ==/UserScript==\n{body}\n")
    }

    #[test]
    fn the_index_keeps_switches_across_restarts_and_reinstalls() {
        let dir = temp("index");
        let mut lib = Library::open(&dir);
        let a = lib.install(&script("A", "// @match *://*/*", "1;"), "", "").unwrap();
        let b = lib.install(&script("B", "// @match *://*/*", "2;"), "var lib=1;", &resources_js(&[("css".into(), "text/css".into(), "YQ==".into())])).unwrap();
        assert!(valid_id(&a) && a != b);
        lib.set_enabled(&b, false).unwrap();
        lib.set_off_for(&a, "work", true).unwrap();
        lib.set_off_for(&a, "play", true).unwrap();
        lib.set_off_for(&a, "play", false).unwrap();
        // The same name and namespace replaces the script and keeps its switches.
        let again = lib.install(&script("A", "// @match *://*/*\n// @version 2", "3;"), "", "").unwrap();
        assert_eq!(again, a);
        assert_eq!(lib.scripts.len(), 2);

        let lib = Library::open(&dir);
        assert_eq!(lib.scripts.len(), 2);
        let (sa, sb) = (lib.get(&a).unwrap(), lib.get(&b).unwrap());
        assert!(sa.enabled && !sb.enabled);
        assert_eq!(sa.off.iter().collect::<Vec<_>>(), ["work"]);
        assert_eq!(sa.meta.version, "2");
        assert!(sa.source.contains("3;"));
        assert_eq!(sb.require, "var lib=1;");
        assert_eq!(sb.resources, r#"[["css","text/css","YQ=="]]"#);
        assert!(lib.page_script("work").is_empty(), "A is off for work and B is disabled: nothing to inject");
        assert!(lib.page_script("home").contains("\"A\""));
        assert!(!lib.page_script("home").contains("\"B\""));

        let mut lib = lib;
        lib.profile_changed("work", Some("job"));
        assert_eq!(Library::open(&dir).get(&a).unwrap().off.iter().collect::<Vec<_>>(), ["job"]);
        lib.profile_changed("job", None);
        assert!(Library::open(&dir).get(&a).unwrap().off.is_empty());
        lib.remove(&b).unwrap();
        let lib = Library::open(&dir);
        assert!(lib.get(&b).is_none() && !["user.js", "req.js", "res.js"].iter().any(|e| dir.join(format!("{b}.{e}")).exists()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_folder_loads_what_it_can() {
        let dir = temp("damaged");
        let mut lib = Library::open(&dir);
        let a = lib.install(&script("A", "// @match *://*/*", "1;"), "", "").unwrap();
        fs::write(dir.join(INDEX), format!("junk\n../../etc\t1\t\n{a}\t1\t\n{a}\t0\t\n0123456789abcdef\t1\t\n")).unwrap();
        let lib = Library::open(&dir);
        assert_eq!(lib.scripts.len(), 1, "junk, a duplicate and a script without a file are skipped");
        assert!(lib.scripts[0].enabled);
        let mut lib = lib;
        assert!(lib.install("nonsense", "", "").is_err());
        assert!(lib.remove("../x").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    fn node() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        [home.join(".local/node/bin/node"), PathBuf::from("node")]
            .into_iter()
            .find(|p| std::process::Command::new(p).arg("--version").output().is_ok_and(|o| o.status.success()))
    }

    fn lib_with(dir: &Path, scripts: &[(&str, &str, &str)]) -> Library {
        let mut lib = Library::open(dir);
        for (name, extra, body) in scripts {
            lib.install(&script(name, extra, body), "", "").unwrap();
        }
        lib
    }

    #[test]
    fn the_generated_wrapper_is_valid_javascript() {
        let Some(node) = node() else { return eprintln!("node not found: skipping the JavaScript syntax check") };
        let dir = temp("syntax");
        let mut lib = lib_with(&dir, &[
            ("Weird \"name\" </script> \u{2028}", "// @match *://*/*\n// @include /a\\/b/i\n// @run-at document-start", "GM_addStyle('a{}'); // trailing comment"),
            ("Two", "// @match <all_urls>\n// @noframes", "return;"),
        ]);
        lib.install(&script("Lib", "// @match *://*/*", "x();"), "var needed = 1;\n", "").unwrap();
        let js = lib.page_script("any");
        assert!(js.contains("var needed = 1;"));
        for (what, text) in [("wrapper", js), ("runtime", RUNTIME.to_string()), ("pull to refresh", include_str!("pull.js").to_string())] {
            let file = dir.join(format!("{}.js", what.replace(' ', "-")));
            fs::write(&file, &text).unwrap();
            let out = std::process::Command::new(&node).arg("--check").arg(&file).output().unwrap();
            assert!(out.status.success(), "{what}: {}", String::from_utf8_lossy(&out.stderr));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// Runs the wrapper in node with a stand-in page, for each address, and returns what ran.
    fn run_in_node(js: &str, url: &str, top: bool, ready: &str) -> Vec<String> {
        let node = node().unwrap();
        let dir = temp("run");
        fs::create_dir_all(&dir).unwrap();
        let (file, harness) = (dir.join("w.js"), dir.join("h.js"));
        fs::write(&file, js).unwrap();
        fs::write(
            &harness,
            format!(
                r#"const u = new URL({url:?});
globalThis.__ran = []; globalThis.window = globalThis; globalThis.top = {top} ? globalThis : {{}};
globalThis.location = {{ href: u.href, protocol: u.protocol, hostname: u.hostname, port: u.port, pathname: u.pathname, search: u.search, assign() {{}} }};
const later = [];
globalThis.document = {{ readyState: {ready:?}, addEventListener: (n, f) => later.push(f), createElement: () => ({{}}), head: {{ appendChild() {{}} }} }};
globalThis.addEventListener = () => {{}};
globalThis.requestIdleCallback = f => later.push(f);
require({file:?}.replace(/\\/g, '/'));
__ran.push('|');
globalThis.document.readyState = 'interactive';
while (later.length) later.shift()();
console.log(JSON.stringify(__ran));"#,
                file = file.to_string_lossy()
            ),
        )
        .unwrap();
        let out = std::process::Command::new(node).arg(&harness).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let _ = fs::remove_dir_all(&dir);
        let line = String::from_utf8(out.stdout).unwrap();
        crate::json::parse(line.trim()).unwrap().arr().unwrap().iter().map(|v| v.str().unwrap().to_string()).collect()
    }

    #[test]
    fn the_wrapper_runs_the_matching_scripts_at_their_time() {
        if node().is_none() {
            return eprintln!("node not found: skipping the wrapper run");
        }
        let dir = temp("wrap");
        let lib = lib_with(&dir, &[
            ("start", "// @match https://*.example.com/*\n// @run-at document-start", "__ran.push('start');"),
            ("end", "// @match https://*.example.com/*", "__ran.push('end');"),
            ("idle", "// @match https://*.example.com/*\n// @run-at document-idle", "__ran.push('idle');"),
            ("excluded", "// @match https://*.example.com/*\n// @exclude *://www.example.com/no/*", "__ran.push('excluded');"),
            ("regex", "// @include /^https:\\/\\/regex\\.test\\/a+$/i", "__ran.push('regex');"),
            ("glob", "// @include http://glob.test/*", "__ran.push('glob');"),
            ("noframes", "// @match <all_urls>\n// @noframes", "__ran.push('noframes');"),
            ("api", "// @match https://api.test/*", "GM_setValue('k', {a: 1}); GM_setValue('n', 2); GM_deleteValue('n'); __ran.push(JSON.stringify(GM_getValue('k')) + GM_listValues() + (GM_getValue('gone', 'dflt')) + (unsafeWindow === window) + GM_info.script.name + (typeof GM.getValue) + (typeof GM_xmlhttpRequest));"),
            ("broken", "// @match https://api.test/*", "throw new Error('boom');"),
            ("own names", "// @match https://names.test/*", "const GM_log = 1, GM = 2; let unsafeWindow = 3; return __ran.push('own' + (GM_log + GM + unsafeWindow));"),
            ("all names", "// @match https://names.test/*", &format!("__ran.push('missing:' + [{}].filter(t => t[1] === 'undefined').map(t => t[0]));", NAMES.map(|n| format!("['{n}', typeof {n}]")).join(","))),
            ("listens", "// @match https://names.test/*", "const id = GM_addValueChangeListener('a', (k, was, now, far) => __ran.push([k, was, now, far].join())); GM_setValue('a', 1); GM_setValue('a', 1); GM_setValue('a', 2); GM_removeValueChangeListener(id); GM_setValue('a', 3); __ran.push(JSON.stringify(GM_getValues({a: 0, b: 7})));"),
        ]);
        let js = lib.page_script("p");
        let ran = |url: &str, top: bool| run_in_node(&js, url, top, "loading");
        // document-start runs at once; the others after parsing, idle last.
        assert_eq!(ran("https://www.example.com/x", true), ["start", "|", "end", "excluded", "noframes", "idle"]);
        assert_eq!(ran("https://www.example.com/no/x", true), ["start", "|", "end", "noframes", "idle"], "exclude wins");
        assert_eq!(ran("https://www.example.com/x", false), ["start", "|", "end", "excluded", "idle"], "@noframes skips frames");
        assert_eq!(ran("https://regex.test/aaa", true), ["|", "regex", "noframes"]);
        assert_eq!(ran("https://regex.test/aab", true), ["|", "noframes"]);
        assert_eq!(ran("http://GLOB.test/x", true), ["|", "glob", "noframes"]);
        assert_eq!(
            ran("https://api.test/", true),
            ["|", "noframes", "{\"a\":1}kdflttrueapifunctionfunction"],
            "values and GM_info work, and a script that throws does not stop the others"
        );
        assert_eq!(ran("https://names.test/", true), ["|", "noframes", "own6", "missing:", "a,,1,false", "a,1,2,false", "{\"a\":3,\"b\":7}"], "a script may use wisp's names for its own, and finds each of them");
        assert_eq!(ran("about:blank", true), ["|"], "never on a page that is not http(s)");
        let _ = fs::remove_dir_all(&dir);
    }
}

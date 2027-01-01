//! A profile as the account keeps it: the JSON of a shared profile (`share.rs`), whole, and with
//! every key that this wisp does not know kept as it came. A day on this computer must not erase what
//! the phone knows about a profile.

use crate::{
    account::hash,
    json::{self, Json},
    network::Proxy,
    share::{self, Cookie, Shared, Storage},
    userscripts::js_string,
};
use std::collections::BTreeSet;

/// What a profile's folder says about it.
#[derive(Clone, Debug, Default)]
pub struct Local {
    pub name: String,
    pub pinned: bool,
    pub lite: bool,
    /// It never goes direct (`network::LOCK`).
    pub locked: bool,
    /// None: it has one that cannot be read now, so what the account knows of it stays.
    pub proxy: Option<Proxy>,
    pub seed: [u8; 16],
    pub last_url: Option<String>,
    /// In percent.
    pub zoom: Option<String>,
    /// The sites it shows with their ads, one a line.
    pub ads_on: Option<String>,
    /// The identity files it has (`identity::FILES`), by name. An empty one is a choice of the default.
    pub look: Vec<(String, String)>,
}

/// What a profile's web view holds.
#[derive(Clone, Default)]
pub struct Logins {
    pub cookies: Vec<Cookie>,
    pub storage: Storage,
    /// The sites that were asked for their storage and answered. What others have is not known.
    pub asked: BTreeSet<String>,
}

/// The record of a profile now: `base`, the last one the account and this device agree on, with what
/// changed here. None when `base` is not a record this wisp can read.
pub fn merge(base: Option<&str>, local: &Local, logins: Option<&Logins>) -> Option<String> {
    let mut out: Vec<(String, String)> = match base {
        Some(text) => json::members(text)?.into_iter().map(|(k, v)| (k, v.to_string())).collect(),
        None => Vec::new(),
    };
    let known = base.map(Shared::from_json);
    if matches!(known, Some(None)) {
        return None;
    }
    let known = known.flatten().unwrap_or_default();
    let logins = logins.cloned();
    let read = logins.is_some();
    let mut logins = logins.unwrap_or_default();
    // Windows says whether a cookie is for one host only. The others do not, but the account may know.
    if !cfg!(windows) {
        for c in &mut logins.cookies {
            if let Some(k) = known.cookies.iter().find(|k| (&k.name, &k.domain, &k.path) == (&c.name, &c.domain, &c.path)) {
                c.host_only = k.host_only;
                if c.same_site.is_empty() {
                    c.same_site = k.same_site;
                }
            }
        }
    }
    logins.cookies.sort_by(|a, b| (&a.domain, &a.path, &a.name, a.host_only).cmp(&(&b.domain, &b.path, &b.name, b.host_only)));
    for (origin, items) in known.storage {
        if !logins.asked.contains(&origin) && !logins.storage.iter().any(|(o, _)| *o == origin) {
            logins.storage.push((origin, items));
        }
    }
    logins.storage.retain(|(_, items)| !items.is_empty());
    logins.storage.sort();
    for (_, items) in &mut logins.storage {
        items.sort();
    }
    let mut texts = std::collections::BTreeMap::new();
    texts.extend(local.last_url.clone().map(|v| ("last_url".to_string(), v)));
    texts.extend(local.zoom.clone().map(|v| ("zoom".to_string(), v)));
    texts.extend(local.look.iter().filter(|(_, v)| !v.is_empty()).cloned());
    let now = Shared {
        name: local.name.clone(),
        texts,
        pinned: local.pinned,
        lite: local.lite,
        locked: local.locked,
        seed: Some(local.seed),
        proxy: local.proxy.clone().unwrap_or_default(),
        cookies: logins.cookies,
        storage: logins.storage,
        ..Shared::default()
    }
    .to_json();
    let had = |out: &[(String, String)], key: &str| out.iter().position(|(k, _)| k == key);
    for (key, value) in json::members(&now)? {
        let at = had(&out, &key);
        let value = match key.as_str() {
            // Not of this device: who made it, and the pages it saw elsewhere.
            "wisp" | "from" | "history" if at.is_some() => continue,
            "cookies" | "storage" if at.is_some() && !read => continue,
            "flags" => {
                let old = at.and_then(|i| json::parse(&out[i].1)?.str().map(str::to_string)).unwrap_or_default();
                let mine = json::parse(value)?.str()?.to_string();
                let words: Vec<&str> = mine.split(' ').chain(old.split(' ').filter(|w| !["pinned", "lite", "lock"].contains(w))).filter(|w| !w.is_empty()).collect();
                js_string(&words.join(" "))
            }
            _ => value.to_string(),
        };
        match at {
            Some(i) => out[i].1 = value,
            None => out.push((key, value)),
        }
    }
    if local.proxy.as_ref().is_some_and(|p| !p.is_on()) {
        out.retain(|(k, _)| k != "proxy");
    }
    if let Some(sites) = &local.ads_on {
        out.retain(|(k, _)| k != "ads_on");
        if !sites.is_empty() {
            out.push(("ads_on".to_string(), js_string(sites)));
        }
    }
    // A choice of the default leaves its key out of the record; no choice made here (no entry) keeps theirs.
    out.retain(|(k, _)| local.look.iter().all(|(file, value)| file != k || !value.is_empty()));
    let out: Vec<String> = out.iter().map(|(k, v)| format!("{}:{v}", js_string(k))).collect();
    Some(format!("{{{}}}", out.join(",")))
}

/// Whether each part of a record of the account is of the kind it is in a record. A part of another
/// kind reads as nothing, and taken in, that would remove what is here (a login, the proxy's lock).
/// `common`: the record of what belongs to no profile.
pub fn sound(text: &str, common: bool) -> bool {
    let Some(all @ Json::Obj(_)) = json::parse(text) else { return false };
    let list = |key: &str, valid: &dyn Fn(&Json) -> bool| {
        all.get(key).is_none_or(|v| v.arr().is_some_and(|rows| rows.iter().all(valid)))
    };
    let text_rows = |n: usize, row: &Json| row.arr().is_some_and(|a| a.len() == n && a.iter().all(|v| v.str().is_some()));
    if common {
        return all.get("wisp").and_then(Json::str) == Some("1") && list("bookmarks", &|row| text_rows(2, row));
    }
    let word = |key: &str| all.get(key).is_none_or(|v| v.str().is_some());
    all.get("name").is_some_and(|v| v.str().is_some())
        && ["flags", "ads_on", "zoom", "last_url"].into_iter().all(word)
        && list("cookies", &|row| text_rows(6, row))
        && list("history", &|row| text_rows(2, row))
        && list("storage", &|site| {
            let Some([origin, entries]) = site.arr() else { return false };
            origin.str().is_some() && entries.arr().is_some_and(|rows| rows.iter().all(|row| text_rows(2, row)))
        })
}

/// The shared record `theirs` with what only `ours` has: bookmarks of other addresses, and keys that
/// `theirs` lacks. None when one of them cannot be read.
pub fn join(theirs: &str, ours: &str) -> Option<String> {
    let mut out: Vec<(String, String)> = json::members(theirs)?.into_iter().map(|(k, v)| (k, v.to_string())).collect();
    for (key, value) in json::members(ours)? {
        let Some(at) = out.iter().position(|(k, _)| *k == key) else {
            out.push((key, value.to_string()));
            continue;
        };
        if key != "bookmarks" {
            continue;
        }
        let (Json::Arr(mut rows), Json::Arr(more)) = (json::parse(&out[at].1)?, json::parse(value)?) else { continue };
        let url = |row: &Json| row.arr().and_then(|r| r.first()).and_then(Json::str).map(str::to_string);
        let have: BTreeSet<Option<String>> = rows.iter().map(url).collect();
        rows.extend(more.into_iter().filter(|row| !have.contains(&url(row))));
        out[at].1 = json::write(&Json::Arr(rows));
    }
    let out: Vec<String> = out.iter().map(|(k, v)| format!("{}:{v}", js_string(k))).collect();
    Some(format!("{{{}}}", out.join(",")))
}

/// A bookmark or a visited page: (address, title).
pub type Page = (String, String);

pub fn is_page(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn page(row: &Json) -> Option<Page> {
    let [url, title] = row.arr()? else { return None };
    Some((url.str().filter(|u| is_page(u))?.to_string(), title.str()?.to_string()))
}

/// The bookmarks of the shared record, each address once.
pub fn bookmarks(text: &str) -> Vec<Page> {
    let all = json::parse(text);
    let rows = all.as_ref().and_then(|j| j.get("bookmarks")?.arr()).unwrap_or_default();
    let mut seen = BTreeSet::new();
    rows.iter().filter_map(page).filter(|p| seen.insert(p.0.clone())).collect()
}

/// The shared record `base` with `pages` as its bookmarks. Everything else stays as it came, also rows
/// of the list that this wisp shows as no page. None when `base` cannot be read.
pub fn with_bookmarks(base: Option<&str>, pages: &[Page]) -> Option<String> {
    let mut out: Vec<(String, String)> = match base {
        Some(text) if json::members(text).is_some() && bookmarks(text) == pages => return Some(text.to_string()),
        Some(text) => json::members(text)?.into_iter().map(|(k, v)| (k, v.to_string())).collect(),
        None => vec![("wisp".to_string(), js_string("1"))],
    };
    let old = base.and_then(json::parse);
    let others = old.as_ref().and_then(|j| j.get("bookmarks")?.arr()).unwrap_or_default().iter().filter(|row| page(row).is_none()).map(json::write);
    let rows: Vec<String> = pages.iter().map(|(url, title)| format!("[{},{}]", js_string(url), js_string(title))).chain(others).collect();
    let rows = format!("[{}]", rows.join(","));
    match out.iter().position(|(k, _)| k == "bookmarks") {
        Some(at) => out[at].1 = rows,
        None => out.push(("bookmarks".to_string(), rows)),
    }
    let out: Vec<String> = out.iter().map(|(k, v)| format!("{}:{v}", js_string(k))).collect();
    Some(format!("{{{}}}", out.join(",")))
}

/// A setting of the shared record (`home`, `search`).
pub fn setting(text: &str, key: &str) -> Option<String> {
    json::parse(text)?.get(key)?.str().map(str::to_string)
}

/// The shared record `base` with the settings of `chosen` in it; an empty one is taken out. None when
/// `base` cannot be read.
pub fn with_settings(base: &str, chosen: &[(String, String)]) -> Option<String> {
    if chosen.iter().all(|(k, v)| setting(base, k).unwrap_or_default() == *v) {
        return Some(base.to_string());
    }
    let mut out: Vec<(String, String)> = json::members(base)?.into_iter().map(|(k, v)| (k, v.to_string())).collect();
    for (key, value) in chosen {
        out.retain(|(k, _)| k != key);
        if !value.is_empty() {
            out.push((key.clone(), js_string(value)));
        }
    }
    let out: Vec<String> = out.iter().map(|(k, v)| format!("{}:{v}", js_string(k))).collect();
    Some(format!("{{{}}}", out.join(",")))
}

/// The account's bookmarks `theirs`, with what was added to or removed from `mine` since `base`.
pub fn three_way(base: &[Page], mine: &[Page], theirs: &[Page]) -> Vec<Page> {
    let has = |all: &[Page], url: &str| all.iter().any(|p| p.0 == url);
    let mut out: Vec<Page> = theirs.iter().filter(|p| !has(base, &p.0) || has(mine, &p.0)).cloned().collect();
    out.extend(mine.iter().filter(|p| !has(base, &p.0) && !has(theirs, &p.0)).cloned());
    out
}

/// Whether `base` has the proxy of `set`, whose password cannot be read here: then the account keeps
/// that one.
pub fn keeps_proxy(base: Option<&str>, set: &Proxy) -> bool {
    base.and_then(Shared::from_json).is_some_and(|s| (s.proxy.kind, &s.proxy.host, s.proxy.port, &s.proxy.user) == (set.kind, &set.host, set.port, &set.user))
}

/// The sites a record knows of: those that saved something, then those in its history.
pub fn origins(text: &str) -> Vec<String> {
    let all = json::parse(text);
    let rows = |key: &str| all.as_ref().and_then(|j| j.get(key)?.arr()).unwrap_or_default().iter().filter_map(|row| row.arr()?.first()?.str());
    let mut seen = BTreeSet::new();
    rows("storage").chain(rows("history")).filter_map(share::origin_of).filter(|o| seen.insert(o.clone())).collect()
}

/// Two records with the same content have the same mark, whatever order or spelling they came in.
pub fn mark(text: &str) -> Option<String> {
    let Json::Obj(mut all) = json::parse(text)? else { return None };
    all.retain(|(key, _)| key != "from");
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let mut sorted = Vec::new();
    for (key, value) in &all {
        let value = match (key.as_str(), value) {
            ("cookies" | "storage", Json::Arr(rows)) => {
                let mut rows: Vec<String> = rows.iter().map(|row| json::write(&in_order(row))).collect();
                rows.sort();
                rows.join("\n")
            }
            _ => json::write(value),
        };
        sorted.push(format!("{key}\n{value}"));
    }
    Some(hash(sorted.join("\n\n").as_bytes()))
}

/// The keys of a site's storage in order; a cookie's fields stay where they are.
fn in_order(row: &Json) -> Json {
    match row.arr() {
        Some([origin, Json::Arr(items)]) => {
            let mut items = items.clone();
            items.sort_by_key(json::write);
            Json::Arr(vec![origin.clone(), Json::Arr(items)])
        }
        _ => row.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::Kind;

    fn cookie(name: &str, value: &str) -> Cookie {
        Cookie { name: name.into(), value: value.into(), domain: "example.com".into(), path: "/".into(), expires: 2_000_000_000, ..Cookie::default() }
    }

    fn local() -> Local {
        Local { name: "work".into(), seed: [7; 16], proxy: Some(Proxy::default()), ..Local::default() }
    }

    fn get(text: &str, key: &str) -> Option<Json> {
        json::parse(text).unwrap().get(key).cloned()
    }

    /// As a phone wrote it, with things this wisp knows nothing of.
    const PHONE: &str = r#"{"wisp":"1","name":"phone","from":"android","tz":"Europe\/Paris","ua":"Mozilla","home":"https://home.example","future":{"n":12345678901234567890,"x":[1, 2]},
        "flags":"pinned sparkle","zoom":"30","history":[["https:\/\/a.example\/","A"]],"seed":"0102030405060708090a0b0c0d0e0f10","proxy":["socks5","p.example","1080","u","p"],
        "cookies":[["sid","1","example.com","/","2000000000","sho"]],"storage":[["https://a.example",[["k","v"]]],["https://b.example",[["k","v"]]]]}"#;

    #[test]
    fn a_new_profile_reads_back_as_a_shared_one() {
        let all = Local { pinned: true, locked: true, last_url: Some("https://example.com/in".into()), zoom: Some("110".into()), ads_on: Some("a.example\nb.example".into()), proxy: Some(Proxy { kind: Kind::Http, host: "p.example".into(), port: 8080, user: "u".into(), pass: "p".into() }), ..local() };
        let logins = Logins { cookies: vec![cookie("b", "2"), cookie("a", "1")], storage: vec![("https://example.com".into(), vec![("z".into(), "1".into()), ("a".into(), "2".into())])], asked: BTreeSet::new() };
        let text = merge(None, &all, Some(&logins)).unwrap();
        let p = Shared::from_json(&text).unwrap();
        assert_eq!((p.name.as_str(), p.pinned, p.lite, p.locked, p.seed), ("work", true, false, true, Some([7; 16])));
        assert_eq!(p.texts.get("zoom").unwrap(), "110");
        assert_eq!(p.texts.get("last_url").unwrap(), "https://example.com/in");
        assert_eq!((p.proxy.host.as_str(), p.proxy.pass.as_str()), ("p.example", "p"));
        assert_eq!(p.cookies.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(p.storage[0].1.len(), 2);
        assert_eq!(get(&text, "ads_on").unwrap().str(), Some("a.example\nb.example"));
    }

    #[test]
    fn what_this_wisp_does_not_know_is_kept_to_the_letter() {
        let text = merge(Some(PHONE), &local(), Some(&Logins::default())).unwrap();
        assert!(text.contains(r#""future":{"n":12345678901234567890,"x":[1, 2]}"#), "{text}");
        for (key, value) in [("tz", "Europe/Paris"), ("ua", "Mozilla"), ("home", "https://home.example"), ("from", "android")] {
            assert_eq!(get(&text, key).unwrap().str(), Some(value));
        }
        assert_eq!(get(&text, "history"), get(PHONE, "history"));
        assert_eq!(get(&text, "flags").unwrap().str(), Some("sparkle"), "not pinned any more; the word it does not know stays");
        assert_eq!(get(&text, "name").unwrap().str(), Some("work"));
        assert_eq!(get(&text, "zoom").unwrap().str(), Some("30"), "a zoom this wisp cannot show, and has not changed");
        assert!(get(&text, "proxy").is_none(), "turned off here");
        assert_eq!(get(&text, "seed").unwrap().str(), Some("07".repeat(16).as_str()));
    }

    #[test]
    fn a_proxy_that_cannot_be_read_now_is_not_erased() {
        let text = merge(Some(PHONE), &Local { proxy: None, locked: true, ..local() }, None).unwrap();
        assert_eq!(get(&text, "proxy"), get(PHONE, "proxy"));
        assert!(Shared::from_json(&text).unwrap().locked);
    }

    /// Another platform may have a kind of proxy this one does not know.
    #[test]
    fn a_proxy_this_wisp_cannot_use_keeps_the_profile_locked_and_stays_in_the_record() {
        let odd = PHONE.replace(r#"["socks5","p.example","1080","u","p"]"#, r#"["quantum","p.example","1080","u","p"]"#);
        let got = Shared::from_json(&odd).unwrap();
        assert!(got.locked && !got.proxy.is_on());
        let text = merge(Some(&odd), &Local { proxy: None, locked: true, ..local() }, None).unwrap();
        assert_eq!(get(&text, "proxy"), get(&odd, "proxy"));
        for none in [r#"["none","","","",""]"#, "null"] {
            assert!(!Shared::from_json(&PHONE.replace(r#"["socks5","p.example","1080","u","p"]"#, none)).unwrap().locked, "{none}");
        }
    }

    #[test]
    fn the_sites_a_record_knows_are_asked_too() {
        assert_eq!(origins(PHONE), ["https://a.example", "https://b.example"]);
        assert_eq!(origins(r#"{"wisp":"1","history":[["https://c.example/x?y","C"],["about:blank",""],["https://c.example/z","C"]]}"#), ["https://c.example"]);
        assert!(origins("{").is_empty());
    }

    #[test]
    fn logins_that_were_not_read_stay_as_they_were() {
        let text = merge(Some(PHONE), &local(), None).unwrap();
        assert_eq!((get(&text, "cookies"), get(&text, "storage")), (get(PHONE, "cookies"), get(PHONE, "storage")));
        // Asked: a, which has something else now, and c. Nobody could ask b.
        let logins = Logins { cookies: vec![], storage: vec![("https://a.example".into(), vec![("new".into(), "1".into())])], asked: ["https://a.example".to_string(), "https://c.example".into()].into() };
        let p = Shared::from_json(&merge(Some(PHONE), &local(), Some(&logins)).unwrap()).unwrap();
        assert!(p.cookies.is_empty());
        let sites: Vec<_> = p.storage.iter().map(|(o, i)| (o.as_str(), i[0].0.as_str())).collect();
        assert_eq!(sites, [("https://a.example", "new"), ("https://b.example", "k")]);
        let empty = Logins { asked: ["https://a.example".to_string(), "https://b.example".into()].into(), ..Logins::default() };
        assert!(Shared::from_json(&merge(Some(PHONE), &local(), Some(&empty)).unwrap()).unwrap().storage.is_empty(), "both answered: nothing there any more");
    }

    /// macOS and Linux do not say whether a cookie is for one host only.
    #[cfg(not(windows))]
    #[test]
    fn a_cookie_for_one_host_stays_that_when_the_browser_does_not_say() {
        let logins = Logins { cookies: vec![Cookie { secure: true, http_only: true, ..cookie("sid", "changed") }, cookie("other", "x")], ..Logins::default() };
        let p = Shared::from_json(&merge(Some(PHONE), &local(), Some(&logins)).unwrap()).unwrap();
        let one = |n: &str| p.cookies.iter().find(|c| c.name == n).unwrap().host_only;
        assert!(one("sid") && !one("other"));
    }

    #[test]
    fn the_same_content_has_the_same_mark_and_other_content_another() {
        let mut logins = Logins { cookies: vec![cookie("a", "1"), cookie("b", "2")], storage: vec![("https://b.example".into(), vec![]), ("https://a.example".into(), vec![("k".into(), "v".into())])], asked: BTreeSet::new() };
        let first = merge(None, &local(), Some(&logins)).unwrap();
        logins.cookies.reverse();
        logins.storage.reverse();
        let again = merge(Some(&first), &local(), Some(&logins)).unwrap();
        assert_eq!(mark(&first), mark(&again));
        assert!(mark(&first).is_some_and(|m| m.len() == 64));
        // Another platform's order and escapes.
        assert_eq!(mark(r#"{"wisp":"1","tz":"a\/b","cookies":[["a","1"],["b","2"]]}"#), mark(r#"{ "cookies":[["b","2"],["a","1"]], "tz":"a/b","wisp":"1","from":"ios"}"#));
        logins.cookies[0].value.push('x');
        assert_ne!(mark(&first), mark(&merge(Some(&first), &local(), Some(&logins)).unwrap()));
        assert_ne!(mark(&first), mark(&merge(Some(&first), &Local { pinned: true, ..local() }, None).unwrap()));
    }

    fn pages(urls: &[&str]) -> Vec<Page> {
        urls.iter().map(|u| (format!("https://{u}.example/"), u.to_string())).collect()
    }

    #[test]
    fn new_bookmarks_change_that_list_and_nothing_else() {
        let base = r#"{"wisp":"1","bookmarks":[["https://a.example/","a"],["ftp://kept","x"]],"home":"https://h.example","new":12345678901234567890}"#;
        assert_eq!(bookmarks(base), pages(&["a"]));
        assert_eq!(with_bookmarks(Some(base), &pages(&["a"])).unwrap(), base, "unchanged: to the letter");
        let text = with_bookmarks(Some(base), &pages(&["b", "a"])).unwrap();
        assert!(text.contains(r#""bookmarks":[["https://b.example/","b"],["https://a.example/","a"],["ftp://kept","x"]]"#), "{text}");
        assert!(text.contains(r#""home":"https://h.example","new":12345678901234567890"#), "{text}");
        assert!(sound(&text, true));
        let new = with_bookmarks(None, &pages(&["a"])).unwrap();
        assert!(sound(&new, true) && bookmarks(&new) == pages(&["a"]));
        assert!(with_bookmarks(Some("["), &[]).is_none());
    }

    #[test]
    fn what_was_added_and_removed_here_goes_on_top_of_the_accounts() {
        let base = pages(&["a", "b", "c"]);
        let mine = pages(&["new", "a", "c"]); // b removed, one added
        let theirs = pages(&["a", "b", "d"]); // c removed there, one added
        assert_eq!(three_way(&base, &mine, &theirs), pages(&["a", "d", "new"]));
        assert_eq!(three_way(&base, &base, &theirs), theirs);
    }

    #[test]
    fn what_is_no_record_is_not_built_upon() {
        for bad in ["", "[]", "{", r#"{"wisp":"2","name":"x"}"#, r#"{"name":"x"}"#] {
            assert!(merge(Some(bad), &local(), None).is_none(), "{bad}");
        }
        assert!(mark("{").is_none());
    }
}

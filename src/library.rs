//! Bookmarks and history, as the sidebar uses them. Bookmarks are one list for all profiles, the
//! account's (`sync::Files::bookmarks`). History is each profile's own file `history` (a page a line:
//! address, tab, title; newest first, as on the iPhone). It is kept on this computer only: no record
//! and no share link takes it along.

use super::{App, Res};
use crate::{network, record, userscripts::js_string};
use std::{collections::BTreeSet, fs, path::Path};

const HISTORY: &str = "history";
const HISTORY_MAX: usize = 200;

fn read(dir: &Path) -> Vec<record::Page> {
    let text = fs::read_to_string(dir.join(HISTORY)).unwrap_or_default();
    let mut seen = BTreeSet::new();
    text.lines().filter_map(|line| line.split_once('\t')).filter(|p| record::is_page(p.0) && seen.insert(p.0)).map(|p| (p.0.to_string(), p.1.to_string())).collect()
}

/// `pages` with a visit to `url` just now. An empty title keeps the one it had.
fn visit(mut pages: Vec<record::Page>, url: &str, title: &str) -> Vec<record::Page> {
    let old = pages.iter().position(|p| p.0 == url).map(|at| pages.remove(at).1);
    let title = if title.is_empty() { old.unwrap_or_default() } else { title.to_string() };
    pages.insert(0, (url.to_string(), title));
    pages.truncate(HISTORY_MAX);
    pages
}

/// The history of a profile that came from a file: what of `text` is history is kept.
pub fn keep_history(dir: &Path, text: &str) -> std::io::Result<()> {
    let mut seen = BTreeSet::new();
    let pages = text.lines().map(|line| line.split_once('\t').unwrap_or((line, ""))).filter(|p| record::is_page(p.0) && seen.insert(p.0));
    let lines: Vec<String> = pages.take(HISTORY_MAX).map(|(url, title)| format!("{url}\t{}\n", one_line(title))).collect();
    if lines.is_empty() { Ok(()) } else { fs::write(dir.join(HISTORY), lines.concat()) }
}

fn one_line(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The pages as the sidebar takes them: [[address, title], ...].
fn rows(pages: &[record::Page]) -> String {
    let rows: Vec<String> = pages.iter().map(|(url, title)| format!("[{},{}]", js_string(url), js_string(title))).collect();
    format!("[{}]", rows.join(","))
}

impl App {
    pub fn bookmarks(&self) -> Vec<record::Page> {
        self.account.files.bookmarks(self.account.secrets.data.as_ref())
    }

    /// The bookmarks, to change them and save them again.
    fn bookmarks_kept(&self) -> std::io::Result<Vec<record::Page>> {
        self.account.files.bookmarks_kept(self.account.secrets.data.as_ref())
    }

    /// The page on screen, if it is one to keep.
    fn page_url(&self) -> Option<String> {
        self.active.as_ref().and_then(|name| self.live.get(name)?.address()).filter(|u| record::is_page(u))
    }

    /// What the sidebar's star shows: "on", "off", or "" for no page.
    pub fn star(&self) -> &'static str {
        match self.page_url() {
            Some(url) if self.bookmarks().iter().any(|p| p.0 == url) => "on",
            Some(_) => "off",
            None => "",
        }
    }

    /// Add the page on screen to the bookmarks, or take it off.
    fn toggle_bookmark(&mut self) -> Res {
        let Some(url) = self.page_url() else { return Ok(()) };
        let mut all = self.bookmarks_kept()?;
        let before = all.len();
        all.retain(|p| p.0 != url);
        if all.len() == before {
            // The title only if it is this page's.
            let titled = self.active.as_ref().and_then(|name| self.live.get(name)).map(|p| &p.title);
            let title = titled.filter(|t| t.0 == url).map(|t| t.1.clone()).unwrap_or_default();
            all.insert(0, (url, title));
        }
        self.account.files.set_bookmarks(&all)?;
        Ok(())
    }

    /// The pages profile `name` visited, newest first. The page it is on has the title it has now: that is
    /// written down only when the profile goes on to another page or sleeps, for a page can change its title all the time.
    pub fn history(&self, name: &str) -> Vec<record::Page> {
        let mut pages = read(&self.root.join(name));
        if let Some((url, title)) = self.live.get(name).map(|p| &p.title).filter(|t| !t.1.is_empty())
            && let Some(page) = pages.iter_mut().find(|p| p.0 == *url)
        {
            page.1.clone_from(title);
        }
        pages
    }

    /// `name` is going to sleep: write down the title its page has now.
    pub fn keep_title(&self, name: &str) {
        let pages = self.history(name);
        if pages != read(&self.root.join(name)) {
            self.set_history(name, &pages);
        }
    }

    fn set_history(&self, name: &str, pages: &[record::Page]) {
        let dir = self.root.join(name);
        // Never a folder for a profile that is gone. A history that cannot be written is only shorter, and
        // one that cannot be read now is longer than `pages`.
        if dir.is_dir() && network::read_kept(&dir.join(HISTORY)).is_ok() {
            let text: String = pages.iter().map(|(url, title)| format!("{url}\t{title}\n")).collect();
            let _ = network::write_atomic(&dir.join(HISTORY), text.as_bytes(), true);
        }
    }

    /// A page of `name` finished loading.
    pub fn visited(&mut self, name: &str) {
        if let Some(url) = self.live.get(name).and_then(crate::Profile::page).filter(|u| record::is_page(u)) {
            let title = self.live.get(name).filter(|p| p.title.0 == url).map(|p| p.title.1.clone()).unwrap_or_default();
            let past = visit(self.history(name), &url, &title); // before the title of the page before goes
            if let Some(p) = self.live.get_mut(name) {
                p.title = (url, title); // listed now: a later title is no new visit
            }
            self.set_history(name, &past);
        }
    }

    /// Fill the dialog of bookmarks and history.
    fn show_bookmarks(&self) -> Res {
        let name = self.active.as_deref().unwrap_or("");
        let past = if name.is_empty() { Vec::new() } else { self.history(name) };
        let js = format!("bookmarks({},{},{})", rows(&self.bookmarks()), rows(&past), js_string(name));
        Ok(self.ui.evaluate_script(&js)?)
    }

    /// Sidebar commands of this file. False for a command that is not one of them.
    pub fn library_cmd(&mut self, cmd: &str, arg: &str) -> Res<bool> {
        match cmd {
            "star" => self.toggle_bookmark()?,
            "bm_show" => self.show_bookmarks()?,
            "bm_del" => {
                let mut all = self.bookmarks_kept()?;
                all.retain(|p| p.0 != arg);
                self.account.files.set_bookmarks(&all)?;
                self.show_bookmarks()?;
            }
            "hist_del" | "hist_clear" => {
                if let Some(name) = self.active.clone() {
                    let mut past = self.history(&name);
                    past.retain(|p| cmd == "hist_del" && p.0 != arg);
                    self.set_history(&name, &past);
                    self.show_bookmarks()?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// A profile's page has another title. With another address it is a visit (a site that changes its
    /// address by itself loads no new page); else it only names a page that is listed (`history`).
    /// Returns whether the sidebar needs redrawing.
    pub fn titled(&mut self, name: &str, title: &str) -> bool {
        let Some(url) = self.live.get(name).and_then(crate::Profile::page).filter(|u| record::is_page(u)) else { return false };
        let title = one_line(title);
        if title.is_empty() {
            return false; // a page on its way; `visited` lists one that never gets a title
        }
        let moved = self.live.get(name).is_some_and(|p| p.title.0 != url);
        let past = moved.then(|| visit(self.history(name), &url, &title)); // before the title of the page before goes
        if let Some(p) = self.live.get_mut(name) {
            p.title = (url, title);
        }
        if let Some(past) = past {
            self.set_history(name, &past);
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_comes_first_once_and_the_oldest_go() {
        let mut pages = Vec::new();
        for n in 0..HISTORY_MAX + 5 {
            pages = visit(pages, &format!("https://{n}.example/"), "t");
        }
        assert_eq!((pages.len(), pages[0].0.as_str()), (HISTORY_MAX, "https://204.example/"));
        pages = visit(pages, "https://100.example/", "");
        assert_eq!((pages.len(), pages[0].clone()), (HISTORY_MAX, ("https://100.example/".to_string(), "t".to_string())));
    }
}

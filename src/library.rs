//! Bookmarks: one list for all profiles, the account's (`sync::Files::bookmarks`), as the sidebar
//! uses them.

use super::{App, Res};
use crate::{record, userscripts::js_string};

/// The pages as the sidebar takes them: [[address, title], ...].
fn rows(pages: &[record::Page]) -> String {
    let rows: Vec<String> = pages.iter().map(|(url, title)| format!("[{},{}]", js_string(url), js_string(title))).collect();
    format!("[{}]", rows.join(","))
}

impl App {
    pub fn bookmarks(&self) -> Vec<record::Page> {
        self.account.files.bookmarks(self.account.secrets.data.as_ref())
    }

    /// The page on screen, if it is one to keep.
    fn page_url(&self) -> Option<String> {
        self.active_view().and_then(|v| v.url().ok()).filter(|u| record::is_page(u))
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
        let mut all = self.bookmarks();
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

    /// Fill the bookmarks' dialog.
    fn show_bookmarks(&self) -> Res {
        Ok(self.ui.evaluate_script(&format!("bookmarks({})", rows(&self.bookmarks())))?)
    }

    /// Sidebar commands of this file. False for a command that is not one of them.
    pub fn library_cmd(&mut self, cmd: &str, arg: &str) -> Res<bool> {
        match cmd {
            "star" => self.toggle_bookmark()?,
            "bm_show" => self.show_bookmarks()?,
            "bm_del" => {
                let mut all = self.bookmarks();
                all.retain(|p| p.0 != arg);
                self.account.files.set_bookmarks(&all)?;
                self.show_bookmarks()?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// A profile's page has another title.
    pub fn titled(&mut self, name: &str, title: String) {
        if let Some(p) = self.live.get_mut(name)
            && let Ok(url) = p.view.url()
        {
            p.title = (url, title);
        }
    }
}

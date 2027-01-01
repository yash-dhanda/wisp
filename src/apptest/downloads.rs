//! Downloads on the Mac, as a page starts them. In a test they go to `.downloads` in its own folder.

use super::*;
use std::path::{Path, PathBuf};

impl Lab {
    fn on_disk(&self) -> Vec<String> {
        let mut all: Vec<String> = fs::read_dir(self.folder()).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        all.sort();
        all
    }

    fn folder(&self) -> PathBuf {
        self.app.root.join(".downloads")
    }

    pub(super) fn page_runs(&mut self, name: &str, js: &str) -> Check {
        self.act(|app| app.live[name].view.evaluate_script(js).map_err(|e| e.to_string()))?
    }

    fn arrives(&mut self, file: &str, holds: &[u8]) -> Check {
        let path = self.folder().join(file);
        self.until(&format!("{file} to be saved"), |_, _| path.exists().then_some(())).map_err(|e| format!("{e}; there are {:?}", self.on_disk()))?;
        ensure(fs::read(&path).is_ok_and(|b| b == holds), &format!("{file} is not what the site sent"))?;
        ensure(quarantined(&path), &format!("macOS is not told that {file} came from the internet"))
    }

    pub(super) fn downloads(&mut self) -> Check {
        let base = self.site.base();
        self.check("files a page offers are saved, whole and under a safe name", |lab| {
            lab.say("newprofile:saver\tnone\t\t\t\t")?;
            lab.say(&format!("go:{base}/title?Files"))?;
            lab.asked("/title?Files", &[], 0)?;
            lab.settled("saver")?;
            let link = |to: &str, name: &str| format!("(() => {{ const a = document.createElement('a'); a.href = {to:?}; a.download = {name:?}; document.body.append(a); a.click(); a.remove(); }})()");
            // By its address, as a type no page can show.
            lab.say(&format!("go:{base}/dl/report.pdf.zip"))?;
            lab.arrives("report.pdf.zip", b"a file")?;
            lab.shows("$('dl-text').textContent", "Saved report.pdf.zip")?;
            lab.holds("!$('dl').hidden && !$('dl-show').hidden && $('dl-stop').hidden")?;
            // The same once more keeps both.
            lab.page_runs("saver", &link(&format!("{base}/dl/report.pdf.zip"), ""))?;
            lab.arrives("report.pdf (1).zip", b"a file")?;
            // One a page could show, but the site says it is a file.
            lab.page_runs("saver", &format!("location.href = '{base}/dl/notes.txt'"))?;
            lab.arrives("notes.txt", b"a file")?;
            // Made by the page itself.
            lab.page_runs("saver", "(() => { const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob(['made here'])); a.download = 'made.txt'; a.click(); })()")?;
            lab.arrives("made.txt", b"made here")?;
            // Neither out of the folder, nor hidden, nor a name that reads as another kind of file.
            lab.page_runs("saver", &link("data:application/octet-stream,x", "../../.sneaky\u{202e}gpj.command"))?;
            lab.until("the odd name", |app, _| (fs::read_dir(app.root.join(".downloads")).ok()?.count() == 5).then_some(()))?;
            let odd = lab.on_disk().into_iter().find(|n| n.contains("sneaky")).ok_or("the file with the odd name is not in the folder")?;
            ensure(!odd.starts_with('.') && !odd.contains('\u{202e}') && odd.ends_with(".command"), &format!("saved as {odd:?}"))?;
            lab.holds("$('dl-text').textContent.startsWith('Saved ')")?;
            lab.click("$('dl-x').click()")?;
            lab.holds("$('dl').hidden")?;
            let page = lab.act(|app| app.live["saver"].view.url().unwrap_or_default())?;
            ensure(page.contains("/title?Files"), &format!("the page went to {page}"))
        })?;
        self.check("a download that is stopped, or whose profile sleeps, leaves nothing behind", |lab| {
            let part = |lab: &Lab| lab.on_disk().into_iter().any(|n| n.contains("drip"));
            for (what, stop) in [("the button", ""), ("sleep", "close:saver")] {
                lab.say("open:saver")?;
                lab.settled("saver")?;
                lab.page_runs("saver", &format!("location.href = '{base}/drip/drip.bin'"))?;
                let folder = lab.folder();
                lab.until("the download to start", |_, _| fs::read_dir(&folder).ok()?.flatten().any(|e| e.file_name().to_string_lossy().contains("drip")).then_some(()))?;
                lab.shows("$('dl-text').textContent", "Downloading drip.bin")?;
                // A profile is not put to sleep to save memory while it does this.
                lab.act(|app| { let was = std::mem::replace(&mut app.max_live, 1); app.active = None; app.evict(); app.max_live = was; })?;
                ensure(lab.app.live.contains_key("saver"), "it was put to sleep in the middle of a download")?;
                // Quitting would lose it: the first time wisp says so and stays.
                ensure(!lab.act(|app| app.may_close())?, "wisp closed in the middle of a download")?;
                lab.holds("document.body.innerText.includes('drip.bin is still downloading')")?;
                ensure(lab.act(|app| app.may_close())?, "asked again, wisp did not close")?;
                lab.app.warned = None;
                if stop.is_empty() { lab.click("$('dl-stop').click()")? } else { lab.say(stop)? }
                lab.idle(700);
                ensure(!part(lab), &format!("{what} left {:?}", lab.on_disk()))?;
                let sent = lab.site.dripped();
                lab.idle(700);
                ensure(lab.site.dripped() == sent, &format!("after {what} the file goes on arriving"))?;
                ensure(lab.act(|app| app.may_close())?, "with nothing on its way wisp did not close")?;
            }
            Ok(())
        })?;
        self.check("one that breaks off is not taken for a whole file", |lab| {
            lab.say("open:saver")?;
            lab.settled("saver")?;
            lab.page_runs("saver", &format!("location.href = '{base}/cut/cut.bin'"))?;
            lab.shows("$('dl-text').textContent.split(':')[0]", "cut.bin was not saved")?;
            ensure(!lab.on_disk().iter().any(|n| n.contains("cut")), &format!("there is {:?}", lab.on_disk()))?;
            lab.say("del:saver")
        })?;
        self.check("a profile with a proxy downloads through it, or not at all", |lab| {
            for kind in [Kind::Socks5, Kind::Http] {
                let (word, mock) = (kind.word(), relay::upstream(kind, lab.site.port, "alice", "s3cret"));
                let name = &format!("files-{word}");
                lab.say(&format!("newprofile:{name}\t{word}\t127.0.0.1\t{}\talice\ts3cret", mock.port))?;
                lab.say(&format!("go:http://{FAR}/title?Far"))?;
                lab.until("the page", |app, _| (app.live.get(name)?.title.1 == "Far").then_some(()))?;
                // The host is known to the proxy only.
                lab.page_runs(name, &format!("location.href = 'http://{FAR}/dl/{name}.bin'"))?;
                lab.arrives(&format!("{name}.bin"), b"a file")?;
                ensure(mock.asked().iter().any(|a| a.contains(FAR)), "the file did not come through the proxy")?;
                // An address the Mac could reach without the proxy, in every way a page can ask for a file.
                let ear = Outside::start()?;
                for (n, how) in ["location.href = TO", "(() => { const a = document.createElement('a'); a.href = TO; a.download = ''; a.click(); })()"].iter().enumerate() {
                    lab.page_runs(name, &how.replace("TO", &format!("'{}/dl/{word}{n}.bin'", ear.base)))?;
                    lab.arrives(&format!("{word}{n}.bin"), b"a file")?;
                }
                ensure(ear.heard() == 0, "a file came round the proxy")?;
                lab.say(&format!("netset:{name}\t{word}\t127.0.0.1\t9\talice\ts3cret"))?;
                lab.until("the profile to wake", |app, _| app.live.contains_key(name).then_some(()))?;
                lab.say(&format!("go:{}/dl/{word}-dead.bin", ear.base))?;
                lab.idle(1500);
                ensure(ear.heard() == 0, "a file came round the dead proxy")?;
                ensure(!lab.on_disk().iter().any(|n| n.contains("dead")), "a file came with a dead proxy")?;
                // The ear does hear: without a proxy it is asked.
                lab.say(&format!("netset:{name}\tnone\t\t\t\t"))?;
                lab.until("the profile to wake", |app, _| app.live.contains_key(name).then_some(()))?;
                lab.say(&format!("go:{}/dl/{word}-none.bin", ear.base))?;
                lab.until("the ear to hear", |_, _| (ear.heard() > 0).then_some(()))?;
                lab.say(&format!("del:{name}"))?;
            }
            Ok(())
        })
    }
}

/// This Mac by its name on the network, which WebKit does give to a proxy, unlike 127.0.0.1. The test
/// proxies take everything to the test site, so what is heard here went round them.
pub(super) struct Outside {
    pub base: String,
    heard: Arc<AtomicUsize>,
}

impl Outside {
    pub fn start() -> Result<Outside, String> {
        let fail = |e: std::io::Error| e.to_string();
        let out = std::process::Command::new("/usr/sbin/scutil").args(["--get", "LocalHostName"]).output().map_err(fail)?;
        let listener = TcpListener::bind("[::]:0").map_err(fail)?;
        let base = format!("http://{}.local:{}", String::from_utf8_lossy(&out.stdout).trim(), listener.local_addr().map_err(fail)?.port());
        let heard = Arc::new(AtomicUsize::new(0));
        let count = heard.clone();
        thread::spawn(move || {
            for _ in listener.incoming() {
                count.fetch_add(1, SeqCst);
            }
        });
        Ok(Outside { base, heard })
    }

    pub fn heard(&self) -> usize {
        self.heard.load(SeqCst)
    }
}

fn quarantined(file: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(file.as_os_str().as_bytes()).unwrap();
    // SAFETY: both strings end in NUL; with no buffer only the size is asked for.
    unsafe { libc::getxattr(path.as_ptr(), c"com.apple.quarantine".as_ptr(), std::ptr::null_mut(), 0, 0, 0) > 0 }
}

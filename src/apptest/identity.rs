//! `--apptest identity` (macOS, needs the internet): a profile without a proxy reaches a real page through
//! the relay with the DNS service chosen, and its pages see the identity chosen for it.

use super::{Check, Lab};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

impl Lab {
    /// `code` on the page of `name`, once it has an answer that is not empty.
    fn page_says(&mut self, name: &str, code: &str) -> Result<String, String> {
        let slot = Arc::new(Mutex::new(String::new()));
        let (name, code, put) = (name.to_string(), code.to_string(), slot.clone());
        let mut again = std::time::Instant::now();
        self.within(Duration::from_secs(30), "the page's answer", move |app, _| {
            let got = put.lock().unwrap().clone();
            if !got.is_empty() && got != "\"\"" {
                return Some(crate::json::parse(&got).and_then(|v| v.str().map(str::to_string)).unwrap_or(got));
            }
            if std::time::Instant::now() >= again {
                again += Duration::from_millis(500);
                let put = put.clone();
                if let Some(p) = app.live.get(&name) {
                    let _ = p.view.evaluate_script_with_callback(&code, move |raw| *put.lock().unwrap() = raw);
                }
            }
            None
        })
    }

    pub(super) fn identity(&mut self) -> Check {
        self.check("a DNS profile loads through the relay, and its pages see the chosen identity", |lab| {
            const CF: &str = "https://1.1.1.1/dns-query";
            lab.act(|app| app.dns = (CF.into(), CF.into(), false))?;
            lab.say("newprofile:d\tnone\t\t\t\t")?;
            lab.say("go:https://example.com/")?;
            let title = "document.readyState==='complete'&&location.host==='example.com'?document.title:''";
            lab.page_says("d", title)?;
            let bytes = lab.act(|app| { let key = app.relay_key("d"); app.relay.as_ref().map_or(0, |r| r.bytes(&key)) })?;
            if bytes < 500 {
                return Err(format!("only {bytes} bytes went through the relay"));
            }
            lab.say("look:d\twindows\tde-DE\tEurope/Paris\toff")?;
            let seen = lab.page_says("d", "document.readyState==='complete'&&location.host==='example.com'?[navigator.userAgent.includes('Windows NT'),navigator.platform,navigator.language,new Date(0).getTimezoneOffset(),typeof RTCPeerConnection].join(' '):''")?;
            if seen != "true Win32 de-DE -60 undefined" {
                return Err(format!("the page saw: {seen}"));
            }
            Ok(())
        })
    }
}

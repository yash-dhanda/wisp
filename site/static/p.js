// A share link opened in an ordinary browser. The key stays in the address, after the #: it is never sent.
// Only the link's number goes to the server, to say whether the profile is still there.
const $ = id => document.getElementById(id);
const m = /^#([A-Za-z0-9_-]{22})\.([A-Za-z0-9_-]{43})$/.exec(location.hash);
const show = id => { for (const s of document.querySelectorAll("[data-state]")) s.hidden = s.id !== id; };
if (!m) show("broken");
else {
  show(/Android/i.test(navigator.userAgent) ? "phone" : "pc");
  $("open").href = `intent://${location.host}/p/${location.hash}#Intent;scheme=https;package=app.wisp;end`;
  for (const b of document.querySelectorAll(".copy")) b.addEventListener("click", async () => {
    try { await navigator.clipboard.writeText(location.href); b.textContent = "Copied"; } catch { b.textContent = "Copy it from the address bar"; }
  });
  fetch("/api/share/" + m[1]).then(async r => {
    if (r.status === 404) return show("gone");
    if (!r.ok) return;
    const { expires } = await r.json();
    for (const e of document.querySelectorAll(".until")) e.textContent = "It works until " + new Date(expires).toLocaleString([], { dateStyle: "medium", timeStyle: "short" }) + ".";
  }, () => {});
}
addEventListener("hashchange", () => location.reload());

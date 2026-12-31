// The top bar's colours, the right download first, and the search in the list of functions.
const bar = document.querySelector(".bar"), dawn = document.getElementById("scene-6");
const tone = () => bar.classList.toggle("day", dawn.getBoundingClientRect().top < innerHeight * 0.2);
addEventListener("scroll", tone, { passive: true });
tone();

const mine = /Android/i.test(navigator.userAgent) ? "android" : /iPhone|iPad/.test(navigator.userAgent) ? "ios" : /Macintosh/.test(navigator.userAgent) && !navigator.maxTouchPoints ? "macos" : null; // an iPad says Macintosh too
if (mine) for (const box of document.querySelectorAll("[data-first]")) {
  const a = box.querySelector(`[data-for="${mine}"]`);
  if (!a) continue;
  if (box.classList.contains("cta")) for (const b of box.children) b.classList.toggle("quiet", b !== a);
  box.prepend(a);
}

const find = document.getElementById("find"), count = document.getElementById("count"), none = document.getElementById("none");
const rows = [...document.querySelectorAll(".fns li")].map(li => ({ li, text: li.textContent.toLowerCase() + " " + li.closest(".group").querySelector("h3").textContent.toLowerCase(), on: li.dataset.on }));
const groups = [...document.querySelectorAll(".group")];
function filter() {
  const words = find.value.toLowerCase().split(/\s+/).filter(Boolean), want = document.querySelector('[name="on"]:checked').value;
  let n = 0;
  for (const r of rows) { const yes = (!want || r.on.includes(want)) && words.every(w => r.text.includes(w)); r.li.hidden = !yes; n += yes; }
  for (const s of groups) s.hidden = !s.querySelector("li:not([hidden])");
  none.hidden = n > 0;
  count.textContent = n + (n === 1 ? " function" : " functions");
}
find.addEventListener("input", filter);
find.form.addEventListener("submit", e => e.preventDefault());
for (const r of document.querySelectorAll('[name="on"]')) r.addEventListener("change", filter);
filter();

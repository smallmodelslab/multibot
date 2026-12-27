import "@fontsource-variable/inter";
import "../base.css";
import "./open.css";

// A link to a thread, for where `multibots://` can't be clicked (`web_link`
// in app/src/links.rs). What it carries, the thread and the text for
// its message box, is after the #, which the browser keeps to itself, and this
// page sends nowhere: it counts no visits.
const opener = document.querySelector<HTMLAnchorElement>(".button")!;
const quote = document.querySelector<HTMLElement>("blockquote")!;

const open = () => {
  const carried = new URLSearchParams(location.hash.slice(1));
  const params = ["id", "text"].flatMap((name) => {
    const value = carried.get(name);
    return value ? [`${name}=${encodeURIComponent(value)}`] : [];
  });
  opener.href = `multibots://app/v1/prompt?${params.join("&")}`;
  quote.textContent = carried.get("text");
  quote.hidden = !quote.textContent;
  if (document.documentElement.dataset.platform !== "mobile")
    location.href = opener.href;
};
open();
// Another such link followed from this page changes only what is after the #.
addEventListener("hashchange", open);

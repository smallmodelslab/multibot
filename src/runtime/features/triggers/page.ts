import { plain } from "../../entities";

// What a web page reads as, in lines of text, without opening it in a
// browser: what its scripts add later is not there.

type Token = { before: (text: string, options: { html: true }) => void };
type Element = Token & {
  tagName: string;
  onEndTag: (act: () => void) => void;
};
// Bun and Cloudflare's workerd both have it.
declare const HTMLRewriter: new () => {
  on: (
    selector: string,
    handlers: { element: (element: Element) => void },
  ) => InstanceType<typeof HTMLRewriter>;
  onDocument: (handlers: {
    text: (chunk: Token & { text: string }) => void;
  }) => InstanceType<typeof HTMLRewriter>;
  transform: (response: Response) => Response;
};

const unseen = new Set([
  "noscript",
  "script",
  "style",
  "svg",
  "template",
  "title",
]);
// Calls `act` where an element ends: at once for one that closes itself, as
// “<path/>” in an icon does.
const atEnd = (element: Element, act: () => void) => {
  try {
    element.onEndTag(act);
  } catch {
    act();
  }
};

// HTMLRewriter ends an unclosed element at its parent's end tag, but not
// when a sibling starts. Supply those ends before matching selectors so
// e.g. both items in <ul><li>one<li>two</ul> match “ul > li”.
const endsBefore = new Map([
  ["li", /^li$/],
  ["dt", /^(dt|dd)$/],
  ["dd", /^(dt|dd)$/],
  [
    "p",
    /^(address|article|aside|blockquote|dd|details|div|dl|dt|fieldset|figcaption|figure|footer|form|h[1-6]|header|hgroup|hr|li|main|menu|nav|ol|p|pre|search|section|table|tbody|td|tfoot|th|tr|ul)$/,
  ],
  ["rt", /^(rt|rp)$/],
  ["rp", /^(rt|rp)$/],
  ["option", /^(option|optgroup|hr)$/],
  ["optgroup", /^(optgroup|hr)$/],
  ["colgroup", /^(?!col$|template$)/],
  ["thead", /^(tbody|tfoot)$/],
  ["tbody", /^(tbody|tfoot)$/],
  ["tr", /^(tr|tbody|tfoot)$/],
  ["th", /^(th|td|tr|tbody|tfoot)$/],
  ["td", /^(th|td|tr|tbody|tfoot)$/],
  ["head", /^(?!(base|link|meta|noscript|script|style|template|title)$)/],
]);
const explicitEnds = (response: Response) => {
  const stack: { name: string }[] = [];
  const close = (token: Token) =>
    token.before(`</${stack.pop()!.name}>`, { html: true });
  return new HTMLRewriter()
    .on("*", {
      element: (element) => {
        const name = element.tagName.toLowerCase();
        while (endsBefore.get(stack.at(-1)?.name ?? "")?.test(name))
          close(element);
        const here = { name };
        stack.push(here);
        atEnd(element, () => {
          if (stack.at(-1) === here) stack.pop();
        });
      },
    })
    .onDocument({
      text: (chunk) => {
        if (stack.at(-1)?.name === "head" && /\S/.test(chunk.text))
          close(chunk);
      },
    })
    .transform(response);
};

// What runs on in a line. Everything else starts one of its own.
const inline = new Set(
  "a abbr b bdi bdo cite code data del dfn em font i ins kbd label mark q s samp small span strong sub sup time u var".split(
    " ",
  ),
);

const linesOf = (text: string) =>
  text
    .split("\n")
    .map((line) => plain(line).replace(/\s+/g, " ").trim())
    .filter(Boolean);

// The lines of a page, or, with a CSS selector, the text of each element it
// picks, as one line each.
export const pageText = async (response: Response, selector?: string) => {
  let hidden = 0;
  let whole = "";
  // The elements picked that are still open, and all of them in order.
  const open: { text: string }[] = [];
  const picked: { text: string }[] = [];
  const add = (text: string) => {
    if (hidden) return;
    whole += text;
    for (const each of open) each.text += text;
  };
  const rewriter = new HTMLRewriter().on("*", {
    element: (element) => {
      const name = element.tagName.toLowerCase();
      if (!inline.has(name)) add("\n");
      const skipped = unseen.has(name);
      if (skipped) hidden += 1;
      atEnd(element, () => {
        if (skipped) hidden -= 1;
        if (!inline.has(name)) add("\n");
      });
    },
  });
  if (selector)
    rewriter.on(selector, {
      element: (element) => {
        const found = { text: "" };
        picked.push(found);
        open.push(found);
        atEnd(element, () => void open.splice(open.indexOf(found), 1));
      },
    });
  await rewriter
    .onDocument({ text: ({ text }) => add(text.replace(/\s+/g, " ")) })
    .transform(selector ? explicitEnds(response) : response)
    .text();
  return selector
    ? picked.flatMap(({ text }) => linesOf(text.replace(/\n/g, " ")))
    : linesOf(whole);
};

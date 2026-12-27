# Chrome Web Store listing

What the Multibot item in the Chrome Web Store Developer Dashboard says. The
package is `MULTIBOTS_VERSION=<version> bun run extension:store` after
`bun run build`; every upload must raise the version.

## Store listing

- **Name:** Multibot (from the manifest)
- **Summary:** Lets Multibot use tabs of its own in your Chrome.
- **Category:** Productivity › Tools
- **Language:** English
- **Description:**

  > Multibot is a bot that runs on your own computers. With this extension, it
  > can use Chrome on this one the way you would: open pages, read them, click,
  > type and scroll, signed in to the sites you are signed in to.
  >
  > It works in tabs of its own, in a window that opens without taking the
  > focus, grouped under the thread they are for. Your own tabs stay out of its
  > reach. While it works, Chrome shows that Multibot is controlling the
  > browser; cancel that bar, or press Stop in the extension, and it stops until
  > you let it go on.
  >
  > It reads long pages and lists whole, such as a group's members in a dialog,
  > scrolling to the end and keeping every row once.
  >
  > Logins you save in Multibot go straight into the page of their own website.
  > The bot is never shown them.
  >
  > The extension needs the Multibot app on the same computer
  > (https://multibots.ca). Turn it on in Multibot's settings, under Browser. It
  > talks only to Multibot, through Chrome's native messaging, never to a
  > server itself; what it reads goes to the model you chose, as
  > https://multibots.ca/privacy/ explains.

- **Icon:** `out/extension/icon.png` (128×128)
- **Screenshots (1280×800):** the bot reading Hacker News and a 1,000-member
  list; Multibot's settings with the extension's popup.
- **Small promo tile (440×280):** the Multibot mark and name.
- **Publisher:** smallmodelslab, contact max@smallmodelslab.ai (Settings;
  shown publicly, verified 2026-11-18)
- **Homepage:** https://multibots.ca
- **Support:** https://github.com/smallmodelslab/multibots/issues

## Privacy practices

- **Single purpose:** Let the Multibot app on this computer use browser tabs
  of its own on the user's behalf.
- **Permissions:**
  - `debugger`: reads the page in the bot's own tab (its accessibility tree,
    text and screenshots) and clicks and types there with trusted input, so the
    bot can use sites as a person does. It attaches only to tabs the bot
    opened.
  - `tabs`: opens, lists, navigates and closes the bot's own tabs, and reads
    their titles and addresses.
  - `tabGroups`: groups each thread's tabs under its title, so the user can see
    which tabs the bot controls.
  - `nativeMessaging`: talks to the Multibot app on the same computer, the
    only source of commands.
  - `storage`: remembers which tabs belong to which thread, and whether the user
    stopped the bot; and, in memory until Chrome closes, what it filled in that
    the bot isn't shown.
  - `alarms`: reconnects to Multibot after it restarts.
- **Host permissions:** none.
- **Remote code:** No. All code ships in the package; the extension never
  runs code it is sent.
- **Data usage:** Website content (pages' text, outline and pictures) and
  web history (the addresses and titles of the bot's own tabs), from those
  tabs only. They go to the Multibot app on the same computer for the
  bot, and from there to the model provider the user chose: ChatGPT through the user's own account, or a model they host.
  Certify: not sold to third parties, not used or transferred for purposes
  unrelated to the single purpose, not used to determine creditworthiness or
  for lending. The privacy policy states the Limited Use commitment.
- **Privacy policy:** https://multibots.ca/privacy/

## Distribution

Public, all regions. Submit with publishing deferred, and publish once a
Multibot release that sets Chrome up is out: older ones have no native
messaging host, so the extension would wait for it.

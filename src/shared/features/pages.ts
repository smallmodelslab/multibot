// What a thread's pages are to a window: reports, dashboards and trackers it
// made, which stay in its library and which it keeps editing in place.

export type PageInfo = {
  id: string;
  title: string;
  // When what it shows changed last, and when its layout did: a window that
  // shows it takes new numbers in place, and a new layout by showing it anew.
  at: number;
  layoutAt: number;
  // The link anyone opens it by, and whether it shows the page as it is now:
  // not while the relay couldn't be reached to take a change.
  shared: { url: string; current: boolean } | null;
};

export type PagesCommands = {
  list: { input: null; result: PageInfo[] };
  // A page as a document for its frame, by its id (app/src/pages).
  frame: { input: string; result: string };
  // Its numbers, as JSON, for a frame that already shows it.
  data: { input: string; result: PageData };
  rename: { input: { page: string; title: string }; result: null };
  // Anyone with the link it answers opens the page as it is now, and as each
  // change leaves it, until it is no longer shared, when the link is dead.
  share: { input: string; result: string };
  unshare: { input: string; result: null };
  // Deleted, it is no longer shared either.
  delete: { input: string; result: null };
  // A button on it runs one of the bot's routines, the user having said so.
  run: { input: { page: string; routine: string }; result: null };
};

export type PageData = { [name: string]: unknown };

// What a page's card holds: which it is, and its title as it was then.
export type PageCard = { page: string; title: string };

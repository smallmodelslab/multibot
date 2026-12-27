// What Multibot and its Chrome extension say to each other, through the native
// messaging host Chrome starts for the extension (src/runtime/browser.ts).
// Multibot asks only for what a thread does in its own tabs; the extension
// carries each out with code of its own, and never runs code it was sent.

export const browserHost = "ai.smallmodelslab.multibots";
// Chrome shows it as the extension's version. An extension Chrome loaded before
// Multibot updated its folder reloads from it when this differs. 2: the
// extension asks the user before it connects. 4: it fills fields with what
// threads aren't shown. 5: tabs are a thread's.
export const browserProtocol = 5;

// A tab of a thread's: Chrome's id for it, and what it shows.
export type BrowserTab = { tab: number; url: string; title: string };

// A long page or list, scrolled through from its top and read whole: its
// text, each line once in the order it appears, the pixels scrolled
// through of how tall it is, how many steps it took, whether it got to
// the end, and what it showed as one tall image, in parts when too tall
// to read as one, the overlap between steps left out.
export type ScrollCapture = {
  text: string[];
  scrolled: number;
  total: number;
  steps: number;
  reachedEnd: boolean;
  images: string[];
};

// Where an action happens: an element by its ref in the tab's snapshot, or
// a point of the tab's screenshot in CSS pixels.
export type BrowserTarget = { ref?: number; x?: number; y?: number };

// A field to fill, by its ref. A password goes only into a field that hides
// what is typed.
export type BrowserField = { ref: number; password?: boolean };
// What goes into it, and where that stays hidden from threads: what the field
// holds, the text wherever this tab shows it, as of a one-time code, or
// wherever any does, until Chrome closes, as of a password.
export type BrowserFilling = BrowserField & {
  text: string;
  hide?: "field" | "tab" | "everywhere";
};

export type BrowserCommand = { thread: string } & (
  | { action: "tabs" }
  | { action: "rename"; name: string }
  | { action: "open"; name: string; url: string }
  | { action: "navigate"; tab: number; url: string }
  | { action: "back"; tab: number }
  | { action: "close"; tab: number }
  | { action: "snapshot"; tab: number; ref?: number }
  | ({ action: "click"; tab: number } & BrowserTarget)
  | {
      action: "type";
      tab: number;
      ref?: number;
      text: string;
      submit?: boolean;
    }
  | { action: "press"; tab: number; key: string }
  // Where the fields are: the origin of the page, or of the frame, that has
  // them all.
  | { action: "origin"; tab: number; fields: BrowserField[] }
  // Fills them, only while that is their origin.
  | {
      action: "fill";
      tab: number;
      origin: string;
      fields: BrowserFilling[];
      submit?: boolean;
    }
  | { action: "screenshot"; tab: number }
  | ({
      action: "scroll_capture";
      tab: number;
      maxSteps?: number;
    } & BrowserTarget)
);

export type BrowserResults = {
  tabs: BrowserTab[];
  rename: null;
  open: BrowserTab;
  navigate: BrowserTab;
  back: BrowserTab;
  close: null;
  snapshot: BrowserTab & { outline: string };
  click: BrowserTab;
  type: BrowserTab;
  press: BrowserTab;
  origin: BrowserTab & { origin: string };
  fill: BrowserTab;
  screenshot: BrowserTab & { image: string; width: number; height: number };
  scroll_capture: BrowserTab & ScrollCapture;
};

// On the line between them: requests carry an id their reply repeats.
export type BrowserRequest = BrowserCommand & { id: number };
// Multibot no longer waits for the one of that id. An extension from before
// it knew this does the command all the same.
export type BrowserCancel = { cancel: number };
export type BrowserReply = { id: number; result?: unknown; error?: string };
// What Multibot tells the extension when it connects: go ahead, reload
// from the folder Multibot updated, or why it can't.
export type BrowserWelcome =
  | { ready: true }
  | { reload: true }
  | { error: string };

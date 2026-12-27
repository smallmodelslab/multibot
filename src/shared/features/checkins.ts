import type { Routine, Trigger } from "@wrkrsh/multibots-runtime";

// What a Suggested routine card holds (`suggested-routine`), which is `add` or
// `dismiss`.
export type SuggestedRoutine = Pick<Routine, "instructions" | "title"> & {
  triggers: Trigger[];
};

// What a card about an app that signed the user out holds (`signed-out`), by
// its slug in Plugins, and once it is connected again, that. `reconnect` asks
// whether it is, and `dismiss` leaves it.
export type SignedOut = { name: string; slug: string; back?: true };

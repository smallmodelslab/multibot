// What the window and the servers share of the user taking over a thread's
// screen.

export type TakeoverCommands = {
  // The user takes the screen of the server asked, in a view of it they have
  // open (`screen.view`): its threads wait until that view is closed.
  take: { input: { session: string }; result: null };
};

// What a thread asks the user to do on a screen, as its card holds it.
export type Step = {
  // What to do, as the bot says it.
  step: string;
  // The computer it is on, by name; its host's id for the server the bot ran
  // on, null for another of the user's computers it reached from there.
  computer: string;
  hostId: string | null;
};

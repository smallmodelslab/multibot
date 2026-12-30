import assert from "node:assert/strict";
import { test } from "node:test";

import type { Approval } from "../../shared/features/approvals";
import { pair, rested, thread, until, type Said } from "../rig";

test("the bot starts, changes, hands work to and deletes its threads", async () => {
  const asked: string[] = [];
  const says: Said[] = [];
  const { close, one, two } = await pair(() => ({ asked, says }));
  const allow = JSON.stringify({ verdict: "allow" });
  const list = () => two.threads.list();
  const by = (title: string) => list().find((each) => each.title === title);
  try {
    const main = await one.threads.handle({ type: "thread.create" });
    await one.threads.welcome();
    // Another server runs this one.
    const taxes = await one.threads.handle(thread("Taxes"));
    await one.threads.handle({
      threadId: taxes.id,
      runsOn: { id: "two", name: "two" },
      type: "thread.update",
    });
    await until(() => one.threads.writer(taxes.id) === "two");
    const say = (text: string) =>
      one.threads.handle({
        threadId: main.id,
        text,
        type: "thread.send",
        uploads: [],
      });

    // Its work runs there, and is answered there.
    says.push(
      {
        input: { task: "Find flights to Rome in May.", title: "Rome" },
        tool: "start_thread",
      },
      allow,
    );
    const answers: Said[] = ["Flights from $700.", "It is on it."];
    says.push(...answers);
    await say("Start a thread for Rome and look for flights in May");
    await rested(one, main.id, 1);
    const rome = by("Rome")!;
    const there = await rested(one, rome.id, 1);
    assert.equal(there.messages.length, 1);
    assert.ok(asked.some((each) => each.includes("not from the user")));

    // What the user can change back goes ahead, on the server writing it.
    says.push(
      [
        {
          input: { id: taxes.id, pinned: true, title: "Tax" },
          tool: "change_thread",
        },
        { input: { icon: "landmark", id: taxes.id }, tool: "change_icon" },
      ],
      "Done.",
    );
    await say("Rename Taxes to Tax, pin it and give it a bank");
    await rested(one, main.id, 2);
    await until(() => by("Tax")?.icon === "landmark");
    assert.ok(by("Tax")!.pinnedAt);

    // The user is asked before one is gone.
    says.push(
      { input: { ids: [taxes.id, rome.id] }, tool: "delete_threads" },
      JSON.stringify({ verdict: "ask", why: "They can't be had back." }),
    );
    await say("Clean up my threads");
    const { messages } = await rested(one, main.id, 3);
    const message = messages.findLast(({ cards }) => cards)!;
    const card = message.cards![0]!;
    const { action, inputs } = card.data as Approval;
    assert.equal(action, "Delete 2 threads");
    assert.match(
      inputs[0]!.value,
      /^Tax \(never used, started .+\)\nRome \(last used .+\)$/,
    );
    assert.equal(list().length, 3);
    // One the user deletes meanwhile doesn't keep the rest.
    await one.threads.handle({ threadId: rome.id, type: "thread.delete" });
    says.push("All tidy.");
    await one.threads.handle({
      threadId: main.id,
      cardId: card.id,
      choice: "once",
      messageId: message.id,
      type: "card.decide",
    });
    await until(() => list().length === 1);
    assert.equal(list()[0]!.id, main.id);
  } finally {
    await close();
  }
});

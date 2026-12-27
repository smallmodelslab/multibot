import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { test } from "node:test";

import { boardGridName } from "../shared/peer";
import { library } from "./features/library";
import {
  folder,
  idle,
  pair,
  server,
  started,
  thread,
  type Said,
  type Server,
} from "./rig";

const cell = (code: string) => ({ tool: "whiteboard", input: { code } });
const png =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const send = (at: Server, threadId: string, text: string, board = true) =>
  at.threads.handle({
    type: "thread.send",
    threadId,
    text,
    uploads: [],
    ...(board && { board: true as const }),
  });

test("a board turn edits a document across cells, sees its screenshot and streams outside chat", async () => {
  const dir = await folder();
  const asked: string[] = [];
  const rendered: string[] = [];
  const sheets: string[] = [];
  const answer = "Added the derivation.";
  const says: Said[] = [
    cell(
      'const paper = await board.typst("= Model", {x: 10, y: 12, width: 360}); await board.text("Question", {x: 400, y: 20})',
    ),
    cell(
      'await board.update(paper.id, {source: paper.source + "\\n$ x^2 $"}); await board.screenshot([paper.id])',
    ),
    answer,
  ];
  let at = await started(
    server({
      dir,
      asked,
      features: [],
      says,
      typeset: async (source) => {
        sheets.push(source);
        return { png, width: 600, height: source.includes("$") ? 400 : 200 };
      },
      renderBoard: async (elements, files) => {
        rendered.push(...elements.map((one) => one.id));
        assert.equal(files[0]?.url, "data:image/png;base64," + png);
        return png;
      },
    }),
  );
  try {
    await at.threads.welcome();
    const threadId = at.threads.bot().main;
    const history = async () =>
      (await at.threads.handle({ threadId, type: "thread.get" }))!.messages;
    const scene = () => at.threads.handle({ threadId, type: "whiteboard.get" });
    const before = (await history()).length;
    await send(at, threadId, "Show the model");
    await idle(at);
    const placed = await scene();
    assert.deepEqual(sheets, ["= Model", "= Model\n$ x^2 $"]);
    const paper = placed.elements.find((e) => e.type === "image")!;
    assert.equal(paper.height, 240);
    assert.deepEqual(paper.customData, { typst: sheets[1] });
    assert.deepEqual(rendered, [paper.id]);
    assert.ok(asked.at(-1)?.includes(png));
    assert.ok(
      at.changes.some(
        (c) => (c as { boardText?: string }).boardText === "Added",
      ),
    );
    assert.ok(
      at.changes.some(
        (c) => (c as { boardText?: string }).boardText === answer,
      ),
    );
    assert.deepEqual(
      (await history()).slice(before).map((m) => [m.role, m.board]),
      [["user", true]],
    );
    await at.threads.close();
    const later: string[] = [];
    at = await started(
      server({
        dir,
        asked: later,
        features: [],
        says: ["Normal reply.", "Only words."],
      }),
    );
    assert.deepEqual((await scene()).elements, placed.elements);
    await send(at, threadId, "Back in chat", false);
    await idle(at);
    assert.equal((await history()).at(-1)?.text, "Normal reply.");
    assert.ok(!later[0]?.includes(png));
    await send(at, threadId, "Make a note");
    await idle(at);
    assert.equal((await scene()).elements.at(-1)?.text, "Only words.");
    assert.equal((await history()).at(-1)?.role, "user");
  } finally {
    await at.threads.close();
    await rm(dir, { recursive: true, force: true });
  }
});

test("a writer with the old REPL cannot discard the point on a dropped prompt", async () => {
  const { one, two, close } = await pair(() => ({
    features: [library],
    says: ["Unpinned."],
  }));
  try {
    const { id: threadId } = await one.threads.handle(thread("Research"));
    await two.replica.meet("one");
    await two.replica.settled(threadId);
    const [writer, client] =
      two.threads.writer(threadId) === "one" ? [one, two] : [two, one];
    writer.can.splice(writer.can.indexOf(boardGridName), 1);
    const prompt = {
      board: true,
      boardAt: [627.5, 242] as [number, number],
      text: "Here",
    } as const;
    await assert.rejects(
      client.ask({ type: "thread.send", threadId, uploads: [], ...prompt }),
      /Update Multibot/,
    );
    await assert.rejects(
      client.ask({
        type: "feature",
        threadId,
        feature: "library",
        name: "send",
        input: { ...prompt, files: [] },
      }),
      /Update Multibot/,
    );
    await client.ask({
      type: "thread.send",
      threadId,
      uploads: [],
      text: "Here",
      board: true,
    });
    await idle(writer);
    const { elements } = await writer.threads.handle({
      type: "whiteboard.get",
      threadId,
    });
    assert.equal(elements.length, 1);
    assert.equal(elements[0]?.text, "Unpinned.");
  } finally {
    await close();
  }
});

test("a dropped prompt reaches the model, grid tools, edits and later prose at its own point", async () => {
  const dir = await folder();
  const asked: string[] = [];
  const at = await started(
    server({
      dir,
      asked,
      features: [],
      says: [
        cell(`const grid = await board.grid()
        for (const invalid of [{cell:"A0"}, {cell:"D2", x:50}, {cell:"A1",dx:200}, {dy:9}]) {
          let rejected = false
          try { await board.text("Bad position", invalid) } catch { rejected = true }
          if (!rejected) throw Error("ambiguous address accepted")
        }
        const title = await board.text("Dropped")
        const box = await board.add({type:"rectangle",cell:"AA2",cols:2,rows:1})
        const moved = await board.update(box.id, {cell:"-A-1",dx:10,dy:15})
        const link = await board.add({type:"arrow",points:[grid.target,{cell:"E3",dx:0,dy:0}]})
        const item = (await board.list()).find(e=>e.id===title.id)
        console.log("target", grid.target.cell, item.cell, item.dx, item.dy, box.cell, moved.cell)`),
        "Drawn.",
        "Second note.",
        "Edited note.",
      ],
    }),
  );
  try {
    await at.threads.welcome();
    const threadId = at.threads.bot().main;
    const drop = (text: string, boardAt: [number, number]) =>
      at.threads.handle({
        type: "thread.send",
        threadId,
        board: true,
        boardAt,
        text,
        uploads: [],
      });
    await assert.rejects(
      drop("Invalid location", [Infinity, 0]),
      /outside the board/,
    );
    const first = await drop("Place this here", [627.5, 242]);
    const second = await drop("A second spot", [5216, -438]);
    await idle(at);
    assert.deepEqual(first.boardAt, [627.5, 242]);
    assert.equal(first.text, "Place this here");
    assert.ok(asked[0]?.includes("cell D2, 27.5 units right and 42 down"));
    assert.ok(
      asked[1]?.includes("target D2 D2 27.5 42 AA2 -A-1"),
      asked[1]?.slice(-800),
    );
    const scene = async () =>
      (
        await at.threads.handle({ type: "whiteboard.get", threadId })
      ).elements.filter((e) => !e.isDeleted);
    const elements = await scene();
    const title = elements.find((e) => e.text === "Dropped")!;
    const box = elements.find((e) => e.type === "rectangle")!;
    const link = elements.find((e) => e.type === "arrow")!;
    assert.deepEqual([title.x, title.y], [627.5, 242]);
    assert.deepEqual(
      [box.x, box.y, box.width, box.height],
      [-190, -185, 360, 160],
    );
    assert.deepEqual(
      [link.x, link.y, link.points],
      [
        627.5,
        242,
        [
          [0, 0],
          [172.5, 158],
        ],
      ],
    );
    const note = elements.find((e) => e.text === "Second note.")!;
    assert.deepEqual([note.x, note.y], [5216, -438]);
    await at.threads.handle({
      type: "message.edit",
      threadId,
      messageId: second.id,
      text: "Fix this note",
    });
    await idle(at);
    assert.ok(asked.at(-1)?.includes("cell AA-3, 16 units right and 162 down"));
    const edit = (await scene()).find((e) => e.text === "Edited note.")!;
    assert.ok(edit.x >= 5200 && edit.y >= -600);
    assert.notDeepEqual([edit.x, edit.y], [note.x, note.y]);
  } finally {
    await at.threads.close();
    await rm(dir, { recursive: true, force: true });
  }
});

test("automatic grid placement skips the full area of documents and spans", async () => {
  const dir = await folder();
  const at = await started(
    server({
      dir,
      features: [],
      typeset: async () => ({ png, width: 600, height: 450 }),
      says: [
        cell(`await board.typst("= Results")
          const opening = await board.grid({cols:3,rows:2})
          if (opening.next.cell !== "D1") throw Error("expected an opening next to the document")
          await board.add({type:"rectangle",cols:3,rows:2})
          await Promise.all([board.text("A note"), board.text("Another")])`),
        "Ready.",
      ],
    }),
  );
  try {
    await at.threads.welcome();
    const threadId = at.threads.bot().main;
    await send(at, threadId, "Arrange this");
    await idle(at);
    const { elements } = await at.threads.handle({
      type: "whiteboard.get",
      threadId,
    });
    assert.deepEqual(
      elements.map((e) => [e.x, e.y]),
      [
        [20, 20],
        [620, 20],
        [620, 420],
        [820, 420],
      ],
    );
    assert.equal(elements[0]?.width, 560);
    assert.equal(elements[0]?.height, 420);
  } finally {
    await at.threads.close();
    await rm(dir, { recursive: true, force: true });
  }
});

test("a drop near a corner reserves every touched cell for the next notes", async () => {
  const dir = await folder();
  const at = await started(
    server({
      dir,
      features: [],
      says: [
        cell(`await board.add({type:"rectangle", width:60,height:50})
      await board.text("Next")
      await board.text("Fixed x", {x:1175})
      await board.text("Fixed y", {y:786})`),
        "Done.",
      ],
    }),
  );
  try {
    await at.threads.welcome();
    const threadId = at.threads.bot().main;
    await at.threads.handle({
      type: "thread.send",
      threadId,
      uploads: [],
      text: "Here",
      board: true,
      boardAt: [1175.27, 786.27],
    });
    await idle(at);
    const { elements } = await at.threads.handle({
      type: "whiteboard.get",
      threadId,
    });
    assert.deepEqual(
      elements.map((e) => [e.x, e.y]),
      [
        [1175.27, 786.27], // A precise drop across F4, G4, F5 and G5.
        [1420, 620], // H4, not another note in F4.
        [1175, 1020],
        [1620, 786],
      ],
    );
  } finally {
    await at.threads.close();
    await rm(dir, { recursive: true, force: true });
  }
});

test("a file prompt uses the board, and a chat queued during it has a separate reply", async () => {
  const dir = await folder();
  const asked: string[] = [];
  const began = Promise.withResolvers<void>();
  const proceed = Promise.withResolvers<void>();
  const at = await started(
    server({
      dir,
      asked,
      features: [library],
      says: [
        async () => {
          began.resolve();
          await proceed.promise;
          return cell(
            `const frame = await board.add({type:"frame", x:-35, y:-70, width:300, height:230, name:"Results"})
            const box = await board.add({type:"rectangle", frameId:frame.id, x:0, y:0, width:230, height:90, text:"Initial", angle:30})
            const label = (await board.list()).find(e=>e.containerId===box.id)
            await board.update(label.id, {fontSize:16})
            const current = await board.get(box.id)
            await board.update(box.id, {angle:current.angle, text:"Net growth", strokeColor:"#373737"})
            const arrow = await board.add({type:"arrow", points:[[100,130],[120,150],[140,130]], angle:90, text:"Total"})
            const {points} = await board.get(arrow.id)
            await board.update(arrow.id, {points:points.map(([x,y])=>[x+40,y])})
            await board.update(frame.id, {x:365, y:-20, width:350})`,
          );
        },
        "Added a summary.",
        "A separate chat answer.",
      ],
    }),
  );
  try {
    await at.threads.welcome();
    const threadId = at.threads.bot().main;
    const ask = (name: string, input: unknown) =>
      at.threads.handle({
        type: "feature",
        feature: "library",
        threadId,
        name,
        input,
      });
    const bytes = Buffer.from("year,change\n2026,3");
    const file = await ask("upload", {
      id: "a",
      at: 0,
      name: "growth.csv",
      type: "text/csv",
      size: bytes.length,
      data: bytes.toString("base64"),
    });
    await ask("send", {
      board: true,
      boardAt: [200, 50],
      text: "Plot this",
      files: [file],
    });
    await began.promise;
    assert.ok(asked[0]?.includes("cell B1, 0 units right and 50 down"));
    await send(at, threadId, "What comes next?", false);
    proceed.resolve();
    await idle(at);
    const { elements } = await at.threads.handle({
      type: "whiteboard.get",
      threadId,
    });
    const label = elements.find((element) => element.type === "text");
    const box = elements.find((element) => element.type === "rectangle");
    assert.equal(
      elements.find((element) => element.type === "frame")?.name,
      "Results",
    );
    assert.ok(Math.abs((box?.angle as number) - Math.PI / 6) < 1e-8);
    assert.equal(label?.text, "Net growth");
    assert.equal(label?.fontSize, 16);
    assert.equal(label?.angle, box?.angle);
    assert.deepEqual([box?.x, box?.y, box?.width], [400, 50, 230]);
    assert.equal(label?.frameId, box?.frameId);
    assert.equal(label!.x + label!.width / 2, 515);
    assert.equal(label?.strokeColor, "#373737");
    const arrow = elements.find((e) => e.type === "arrow")!;
    assert.deepEqual([arrow.x, arrow.y, arrow.angle], [140, 130, Math.PI / 2]);
    assert.deepEqual(arrow.points, [
      [0, 0],
      [20, 20],
      [40, 0],
    ]);
    const total = elements.find((e) => e.containerId === arrow.id)!;
    assert.equal(total.angle, 0);
    assert.deepEqual(
      [total.x + total.width / 2, total.y + total.height / 2],
      [150, 140],
    );
    assert.ok(asked[0]?.includes("attachments/growth.csv"));
    assert.ok(!asked[0]?.includes("board.typst("));
    assert.ok(!asked[0]?.includes("board.screenshot("));
    assert.ok(!asked[0]?.includes("send_files"));
    assert.ok(asked.at(-1)?.includes("send_files"));
    const detail = await at.threads.handle({ type: "thread.get", threadId });
    assert.equal(detail!.thread.boardText, undefined);
    assert.deepEqual(
      detail!.messages.slice(-3).map((m) => m.text),
      ["Plot this", "What comes next?", "A separate chat answer."],
    );
  } finally {
    proceed.resolve();
    await at.threads.close();
    await rm(dir, { recursive: true, force: true });
  }
});

test("a frame carries its end of an arrow and leaves the other end attached outside", async () => {
  const dir = await folder();
  const at = await started(
    server({
      dir,
      features: [],
      says: [cell('await board.update("frame", {x: 50, y: 25})'), "Moved."],
    }),
  );
  try {
    await at.threads.welcome();
    const threadId = at.threads.bot().main;
    const shape = {
      version: 1,
      versionNonce: 1,
      index: null,
      updated: Date.now(),
      isDeleted: false,
      x: 0,
      y: 0,
      width: 200,
      height: 200,
    };
    await at.threads.handle({
      type: "whiteboard.save",
      threadId,
      elements: [
        { ...shape, type: "frame", id: "frame" },
        {
          ...shape,
          type: "rectangle",
          id: "outside",
          x: 400,
          boundElements: [{ type: "arrow", id: "link" }],
        },
        {
          ...shape,
          type: "arrow",
          id: "link",
          frameId: "frame",
          x: 100,
          y: 100,
          width: 300,
          height: 0,
          points: [
            [0, 0],
            [300, 0],
          ],
          endBinding: { elementId: "outside" },
        },
      ],
    });
    await send(at, threadId, "Move the frame");
    await idle(at);
    const { elements } = await at.threads.handle({
      type: "whiteboard.get",
      threadId,
    });
    const link = elements.find((e) => e.id === "link")!;
    assert.deepEqual([link.x, link.y], [150, 125]);
    assert.deepEqual(link.points, [
      [0, 0],
      [250, -25],
    ]);
    assert.deepEqual(link.endBinding, { elementId: "outside" });
  } finally {
    await at.threads.close();
    await rm(dir, { recursive: true, force: true });
  }
});

test("board notes made offline on two computers survive reunion", async () => {
  const dirs = [await folder(), await folder()];
  const all = new Map<string, Server>();
  let connected = false;
  for (const [i, hostId] of ["one", "two"].entries()) {
    all.set(
      hostId,
      server({
        dir: dirs[i]!,
        hostId,
        features: [],
        others: () =>
          new Map(connected ? [...all].filter(([id]) => id !== hostId) : []),
        says: [cell(`await board.text("${hostId}")`), "Added a note."],
      }),
    );
  }
  const one = all.get("one")!;
  const two = all.get("two")!;
  const meet = async () => {
    connected = true;
    await one.replica.meet("two");
    await two.replica.meet("one");
    await one.replica.retry();
    await two.replica.retry();
  };
  try {
    await started(one);
    await one.threads.welcome();
    const threadId = one.threads.bot().main;
    await started(two);
    await meet();
    connected = false;
    for (const at of all.values()) {
      await send(at, threadId, "Add a note");
      await idle(at);
    }
    await meet();
    for (const at of all.values()) {
      const board = await at.threads.handle({
        type: "whiteboard.get",
        threadId,
      });
      assert.deepEqual(board.elements.map((e) => e.text).sort(), [
        "one",
        "two",
      ]);
    }
  } finally {
    for (const at of all.values()) await at.threads.close();
    for (const dir of dirs) await rm(dir, { recursive: true, force: true });
  }
});

test("a concurrent user edit survives a slow typeset and an old copy cannot resurrect a deletion", async () => {
  const dir = await folder();
  const asked: string[] = [];
  const began = Promise.withResolvers<void>();
  const proceed = Promise.withResolvers<void>();
  const at = await started(
    server({
      dir,
      asked,
      features: [],
      says: [
        cell('const doc = await board.typst("= Original")'),
        cell('await board.update(doc.id, {source:"= Older model edit"})'),
        "Kept your edit.",
      ],
      typeset: async (source) => {
        if (source.includes("Older")) {
          began.resolve();
          await proceed.promise;
        }
        return { png, width: 600, height: 200 };
      },
    }),
  );
  try {
    await at.threads.welcome();
    const threadId = at.threads.bot().main;
    const scene = () => at.threads.handle({ threadId, type: "whiteboard.get" });
    await send(at, threadId, "Write a title");
    await began.promise;
    const [before] = (await scene()).elements;
    assert.ok(before);
    const mine = {
      ...before,
      version: before.version + 1,
      customData: { typst: "= User edit" },
    };
    await at.threads.handle({
      type: "whiteboard.save",
      threadId,
      elements: [mine],
    });
    proceed.resolve();
    await idle(at);
    assert.ok(asked.at(-1)?.includes("changed. Read it again"));
    assert.deepEqual((await scene()).elements, [mine]);
    await at.threads.handle({
      type: "whiteboard.save",
      threadId,
      elements: [
        {
          ...mine,
          version: mine.version + 1,
          isDeleted: true,
          updated: Date.now() - 365 * 86_400_000,
        },
      ],
    });
    await at.threads.handle({
      type: "whiteboard.save",
      threadId,
      elements: [mine],
    });
    const removed = (await scene()).elements;
    assert.equal(removed.length, 1);
    assert.ok(removed[0]!.isDeleted && !removed[0]!.customData);
  } finally {
    proceed.resolve();
    await at.threads.close();
    await rm(dir, { recursive: true, force: true });
  }
});

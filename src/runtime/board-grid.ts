import {
  boardBounds,
  cellSize,
  gridAddress,
  gridOrigin,
  type BoardElement,
} from "@wrkrsh/whiteboard/scene";
import { z } from "zod";

// Positions in a scene are still absolute, so zoom, panning and additions
// above or to the left of A1 never change a cell's address.
export const coordinate = z.number().min(-1e6).max(1e6);
export const boardPoint = z.tuple([coordinate, coordinate]);
export const margin = 20;
const span = z.number().int().min(1).max(250);
export const spanSize = (cells: number) => cells * cellSize - 2 * margin;
const area = z.strictObject({ cols: span.default(1), rows: span.default(1) });
const offset = z.number().min(0).lt(cellSize);
const address = z.strictObject({
  cell: z.string().max(20),
  dx: offset.optional(),
  dy: offset.optional(),
});

const resolve = (value: z.infer<typeof address>) => {
  const { x, y } = gridOrigin(value.cell);
  return boardPoint.parse([x + (value.dx ?? margin), y + (value.dy ?? margin)]);
};

export const pathPoint = z.union([
  boardPoint,
  address.transform(resolve),
  z
    .string()
    .max(20)
    .transform((cell) => resolve({ cell })),
]);

// Resolve grid fields before the element-specific validator. This keeps
// position and span options out of the persisted Excalidraw elements.
export const onGrid = (
  method: "add" | "text" | "typst" | "update",
  value: unknown,
) => {
  const { cell, dx, dy, cols, rows, ...rest } = z
    .record(z.string(), z.unknown())
    .parse(value ?? {});
  const type = method === "add" ? rest.type : method;
  if (!type)
    throw new Error(
      'Give an element type, for example {type:"rectangle",cell:"D2"}.',
    );
  if (cols !== undefined || rows !== undefined) {
    if (type === "text")
      throw new Error(
        "Text sizes itself. Use fontSize instead of cols or rows.",
      );
    if (
      rows !== undefined &&
      (type === "typst" || (method === "update" && "source" in rest))
    )
      throw new Error(
        "Typst takes cols only. The source determines the height.",
      );
    if (
      "points" in rest ||
      type === "line" ||
      type === "arrow" ||
      type === "freedraw"
    )
      throw new Error(
        "Give each path point a cell instead of setting cols or rows.",
      );
  }
  if (cell !== undefined || dx !== undefined || dy !== undefined) {
    if ("points" in rest)
      throw new Error(
        "Give each path point a cell instead of setting a cell for the whole path.",
      );
    if ("x" in rest || "y" in rest)
      throw new Error("Use either cell with dx and dy or absolute x and y.");
    [rest.x, rest.y] = resolve(address.parse({ cell, dx, dy }));
  }
  if (cols !== undefined) {
    if ("width" in rest) throw new Error("Use cols or width, not both.");
    rest.width = spanSize(span.parse(cols));
  }
  if (rows !== undefined) {
    if ("height" in rest) throw new Error("Use rows or height, not both.");
    rest.height = spanSize(span.parse(rows));
  }
  return rest;
};

export const addressOf = (point: [number, number]) =>
  gridAddress(point[0], point[1]);

export const promptLocation = (point: [number, number]) => {
  const { cell, dx, dy } = addressOf(point);
  return `The user dropped this prompt in cell ${cell}, ${dx} units right and ${dy} down from its top left. Use await board.grid() for the exact target. Inspect the work here before making changes.`;
};

type Box = { x: number; y: number; width: number; height: number };

// Reserve whole cells, even when a small object sits near the far corner.
// Exact drops and explicit positions still work within a cell.
const occupiedCells = (item: Box) => {
  const x = Math.floor(item.x / cellSize) * cellSize;
  const y = Math.floor(item.y / cellSize) * cellSize;
  const edge = (end: number) => Math.ceil(end / cellSize) * cellSize;
  return {
    x,
    y,
    width: Math.max(cellSize, edge(item.x + item.width) - x),
    height: Math.max(cellSize, edge(item.y + item.height) - y),
  };
};

// Try the user's precise point first. Then use a six-column reading order
// starting at their cell, skipping the full footprints of existing objects.
// Jump past obstructions instead of iterating through empty rows on big boards.
export function freePosition(
  scene: readonly BoardElement[],
  target?: [number, number],
  size: Box = { x: 0, y: 0, width: spanSize(1), height: spanSize(1) },
  fixed: { x?: number; y?: number } = {},
): { x: number; y: number } {
  // With just y specified, scan across that row instead of down a column.
  const sideways = fixed.y !== undefined;
  const axis = fixed.x ?? fixed.y;
  const turn = ({ x, y, width, height }: Box) =>
    sideways
      ? { x: y, y: x, width: height, height: width }
      : { x, y, width, height };
  const point = (x: number, y: number) =>
    sideways ? { x: y, y: x } : { x, y };
  const box = turn(size);
  const taken = scene
    .flatMap((element) => boardBounds([element]) ?? [])
    .map(turn);
  const across = (x: number, item: Box) =>
    x + box.x + box.width + margin > item.x &&
    x + box.x < item.x + item.width + margin;
  if (target) {
    const spot = point(...target);
    const x = axis ?? spot.x;
    const y = spot.y;
    if (
      !taken.some(
        (item) =>
          across(x, item) &&
          y + box.y + box.height + margin > item.y &&
          y + box.y < item.y + item.height + margin,
      )
    )
      return point(x, y);
  }

  const origin = target ? gridOrigin(addressOf(target).cell) : { x: 0, y: 0 };
  const start = point(origin.x, origin.y);
  const columns =
    axis !== undefined
      ? 1
      : Math.max(1, 7 - Math.ceil((box.width + 2 * margin) / cellSize));
  const occupied = taken.map(occupiedCells).sort((a, b) => a.y - b.y);
  let best: { x: number; y: number } | undefined;
  for (let i = 0; i < columns; i++) {
    const x = axis ?? start.x + i * cellSize + margin;
    let y = start.y + margin;
    for (const item of occupied) {
      if (item.y >= y + box.y + box.height + margin) break;
      if (!across(x, item)) continue;
      const below = item.y + item.height + margin - box.y;
      if (below > y) y += Math.ceil((below - y) / cellSize) * cellSize;
    }
    if (
      coordinate.safeParse(x).success &&
      coordinate.safeParse(y).success &&
      (!best || y < best.y)
    )
      best = { x, y };
    if (best?.y === start.y + margin) break;
  }
  if (!best && target) return freePosition(scene, undefined, size, fixed);
  if (!best) throw new Error("No space here. Choose a grid cell closer to A1.");
  return point(best.x, best.y);
}

export function gridLayout(
  scene: readonly BoardElement[],
  target: [number, number] | undefined,
  options: unknown,
) {
  const { cols, rows } = area.parse(options === undefined ? {} : options);
  const next = freePosition(scene, target, {
    x: 0,
    y: 0,
    width: spanSize(cols),
    height: spanSize(rows),
  });
  return {
    cellSize,
    margin,
    target: target ? addressOf(target) : null,
    next: gridAddress(next.x, next.y),
  };
}

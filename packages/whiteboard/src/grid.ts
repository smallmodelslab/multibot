// Keep the addresses in sync with app/crates/whiteboard/src/grid.rs.
// A1 starts at the board origin. The grid extends across both axes without
// renaming any cells when the board grows to the left or above it.
export const cellSize = 200;

const column = (index: number) => {
  let name = "";
  for (let n = index < 0 ? -index : index + 1; n > 0; n = Math.floor((n - 1) / 26))
    name = String.fromCharCode(65 + ((n - 1) % 26)) + name;
  return index < 0 ? "-" + name : name;
};

export const gridAddress = (x: number, y: number) => {
  const across = Math.floor(x / cellSize);
  const down = Math.floor(y / cellSize);
  // Avoid subtraction noise in human and model prompts (e.g. 27.100000000000023).
  // An offset just inside the far edge still belongs to this cell.
  const offset = (value: number) => {
    const rounded = Math.round(value * 1e8) / 1e8;
    return rounded === cellSize ? value : rounded;
  };
  return {
    cell: column(across) + (down < 0 ? down : down + 1),
    dx: offset(x - across * cellSize),
    dy: offset(y - down * cellSize),
  };
};

export const gridOrigin = (cell: string) => {
  const match = /^(-?)([A-Z]+)(-?[1-9][0-9]*)$/.exec(cell.trim().toUpperCase().replaceAll("−", "-"));
  if (!match) throw new Error("Use a grid cell such as D2 or AA12.");
  let across = 0;
  for (const letter of match[2]!) across = across * 26 + letter.charCodeAt(0) - 64;
  const down = Number(match[3]);
  return {
    x: (match[1] ? -across : across - 1) * cellSize,
    y: (down < 0 ? down : down - 1) * cellSize,
  };
};

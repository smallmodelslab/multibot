// Run one write at a time, even when the previous one failed.
export const writeQueue = () => {
  let tail = Promise.resolve();
  return <T>(run: () => Promise<T>) => {
    const next = tail.then(run, run);
    tail = next.then(
      () => {},
      () => {},
    );
    return next;
  };
};

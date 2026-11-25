interface Point {
  x: number;
  y: number;
}

function total(items: number[]): number {
  let result: number = 0;
  for (const item of items) {
    result += item;
  }
  return result;
}

function main(): void {
  const origin: Point = { x: 1, y: 2 };
  const values: number[] = [1, 2, 3, 4];
  const s: number = total(values);
  console.log("sum", s, origin.x);
}

main();

class Point {
  constructor(x, y) {
    this.x = x;
    this.y = y;
  }
}

function total(items) {
  let result = 0;
  for (const item of items) {
    result += item;
  }
  return result;
}

function main() {
  console.log("starting");
  const data = { name: "demo", points: [new Point(1, 2), new Point(3, 4)], nested: { a: [1, 2, { deep: true }] } };
  const values = [1, 2, 3, 4];
  for (let i = 0; i < 5; i++) {
    console.log("loop", i);
  }
  const s = total(values);
  console.log("sum", s);
  throw new Error("boom");
}

main();

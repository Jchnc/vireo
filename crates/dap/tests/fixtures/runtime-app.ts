function total(items: number[]): number {
  let result = 0;
  for (const item of items) {
    result += item;
  }
  return result;
}

console.log("starting");
const values = [1, 2, 3, 4];
const sum = total(values);
console.log("sum", sum);

const test = require("node:test");
const assert = require("node:assert");

function add(a, b) {
  return a + b;
}

test("adds", () => {
  const sum = add(2, 3);
  assert.strictEqual(sum, 5);
});

test("subtracts", () => {
  assert.strictEqual(3 - 2, 1);
});

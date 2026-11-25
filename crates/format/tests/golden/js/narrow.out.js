import { a, b as c, d } from "./mod.js";
import fs from "node:fs";
const x = {
    a: 1,
    "b-c": 2,
    d: [1, 2, 3],
    e: {
        f: function () {
            return 1;
        },
    },
};
/** Adds numbers.
 * @param {number} a
 */
export async function add(a, b = 2, ...rest) {
    const { data: { items = [] } = {} } =
        await fetch(
            `https://example.com/${a}?q=${encodeURIComponent(b)}`
        )
            .then((r) => r.json())
            .catch(() => ({}));
    if (a > b) return a;
    else if (a < b) {
        return b;
    }
    for (let i = 0; i < 10; i++) {
        if (i % 2) continue;
        console.log(i);
    } // loop
    label: while (true) {
        break label;
    }
    switch (a) {
        case 1:
        case 2:
            return "one-two";
        default: {
            break;
        }
    }
    return (a?.b?.[c] ?? rest.length)
        ? items
              .map((item) => item.id)
              .filter(Boolean)
              .reduce((acc, id) => acc + id, 0)
        : null;
}
class Foo extends Bar {
    static #count = 0;
    #secret = "x";
    constructor(...args) {
        super(...args);
        this.value = args[0];
    }
    get size() {
        return this.#secret.length;
    }
    static create() {
        return new Foo();
    }
    async *gen() {
        yield* other();
    }
}
const veryLongVariableNameForTheResult =
    someFunction(
        argumentNumberOne,
        argumentNumberTwo,
        argumentNumberThree
    );
const re = /ab+c/gi,
    big = 123_456n,
    hex = 0xff,
    f = 0.5,
    e = 1e5;
try {
    risky();
} catch {
    recover();
} finally {
    done();
}
export default { x, add };
export * from "./more.js";
const fn = function* () {};
if (a) b();
else c();
var t = a ? b : c ? d : e;
new Promise((resolve, reject) =>
    setTimeout(resolve, 1000)
);

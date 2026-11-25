import type { Foo, Bar } from "./types";
import { type Baz, qux } from "./qux";
export interface User<T extends object = Record<string, unknown>>
  extends Base,
    Other {
  readonly id: number;
  name?: string;
  tags: Array<string> | null;
  method<K extends keyof T>(key: K, ...rest: unknown[]): T[K];
  [key: string]: unknown;
}
type Mapped<T> = {
  readonly [K in keyof T]?: T[K] extends Function ? never : T[K];
};
type LongUnion =
  | "alpha"
  | "bravo"
  | "charlie"
  | "delta"
  | "echo"
  | "foxtrot"
  | "golf"
  | "hotel"
  | "india";
type Cond<T> = T extends string ? "s" : T extends number ? "n" : never;
enum Color {
  Red,
  Green = "green",
  Blue = 1 << 2,
}
declare module "x" {
  export function f(): void;
}
namespace NS {
  export const a = 1;
}
abstract class Shape<T> implements Drawable {
  private readonly cache = new Map<string, T>();
  protected abstract area(): number;
  constructor(
    public name: string,
    private size?: number,
  ) {
    super();
  }
  @log()
  @bound
  static of<T>(this: void, value: T): Shape<T> {
    return null!;
  }
  overload(a: string): string;
  overload(a: number): number;
  overload(a: any) {
    return a;
  }
}
export const config = { retries: 3, mode: "fast" } as const satisfies Config;
function assertIsString(val: any): asserts val is string {}
let tuple: [a: number, b?: string, ...rest: boolean[]] = [1];
const x = <T>(v: T) => v;
export default async function main(args: string[] = []): Promise<void> {
  const result = await run<number>(args.map((a) => a.trim()) as string[]);
  for await (const chunk of stream) {
    process(chunk!);
  }
}
let u: unique symbol;
type Fn = (a: number, b: string) => void;
const veryLongFunctionCall = someObject.someMethod<
  GenericArgumentOne,
  GenericArgumentTwo
>(firstArgument, secondArgument);

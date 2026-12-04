import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createServer, type Server } from "node:http";
import { afterEach, beforeEach, describe, test as nodeTest } from "node:test";

type TestFn = () => void | Promise<void>;

interface TestCallable {
  (name: string, fn: TestFn): void;
  each<T>(cases: readonly T[]): (name: string, fn: (arg: T) => void | Promise<void>) => void;
}

const testImpl = ((name: string, fn: TestFn) => {
  nodeTest(name, fn);
}) as TestCallable;

testImpl.each = function each<T>(cases: readonly T[]) {
  return (name: string, fn: (arg: T) => void | Promise<void>) => {
    for (const item of cases) {
      const label = name.replace(/%[sdifjo]/u, () => String(item));
      nodeTest(label, () => fn(item));
    }
  };
};

export const test: TestCallable = testImpl;
export { afterEach, beforeEach, describe };

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function matchesSubset(actual: unknown, expected: unknown): boolean {
  if (Object.is(actual, expected)) return true;
  if (Array.isArray(expected)) {
    if (!Array.isArray(actual) || actual.length !== expected.length) return false;
    return expected.every((item, idx) => matchesSubset(actual[idx], item));
  }
  if (isPlainObject(expected)) {
    if (!isPlainObject(actual)) return false;
    return Object.entries(expected).every(([key, val]) => key in actual && matchesSubset(actual[key], val));
  }
  return false;
}

function makeMatchers(actual: unknown, negated: boolean) {
  const check = (passed: boolean, message: string) => {
    if (negated ? passed : !passed) {
      assert.fail(message);
    }
  };

  return {
    toBe(expected: unknown) {
      check(Object.is(actual, expected), `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to be ${JSON.stringify(expected)}`);
    },
    toEqual(expected: unknown) {
      let equal = false;
      try {
        assert.deepStrictEqual(actual, expected);
        equal = true;
      } catch {
        equal = false;
      }
      check(equal, `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to equal ${JSON.stringify(expected)}`);
    },
    toContain(needle: unknown) {
      let found = false;
      if (typeof actual === "string") {
        found = actual.includes(String(needle));
      } else if (Array.isArray(actual)) {
        found = actual.includes(needle);
      }
      check(found, `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to contain ${JSON.stringify(needle)}`);
    },
    toMatch(pattern: RegExp | string) {
      const str = String(actual);
      const matched = typeof pattern === "string" ? str.includes(pattern) : pattern.test(str);
      check(matched, `Expected ${JSON.stringify(str)} ${negated ? "not " : ""}to match ${String(pattern)}`);
    },
    toStartWith(prefix: string) {
      const str = String(actual);
      check(str.startsWith(prefix), `Expected ${JSON.stringify(str)} ${negated ? "not " : ""}to start with ${JSON.stringify(prefix)}`);
    },
    toHaveLength(expected: number) {
      const len = (actual as { length?: number } | null | undefined)?.length;
      check(len === expected, `Expected length ${len} ${negated ? "not " : ""}to be ${expected}`);
    },
    toBeNull() {
      check(actual === null, `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to be null`);
    },
    toBeDefined() {
      check(actual !== undefined, `Expected value ${negated ? "not " : ""}to be defined`);
    },
    toBeUndefined() {
      check(actual === undefined, `Expected value ${negated ? "not " : ""}to be undefined`);
    },
    toBeTruthy() {
      check(Boolean(actual), `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to be truthy`);
    },
    toBeFalsy() {
      check(!actual, `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to be falsy`);
    },
    toBeGreaterThan(expected: number) {
      check(typeof actual === "number" && actual > expected, `Expected ${String(actual)} ${negated ? "not " : ""}to be > ${expected}`);
    },
    toBeGreaterThanOrEqual(expected: number) {
      check(typeof actual === "number" && actual >= expected, `Expected ${String(actual)} ${negated ? "not " : ""}to be >= ${expected}`);
    },
    toBeLessThan(expected: number) {
      check(typeof actual === "number" && actual < expected, `Expected ${String(actual)} ${negated ? "not " : ""}to be < ${expected}`);
    },
    toBeLessThanOrEqual(expected: number) {
      check(typeof actual === "number" && actual <= expected, `Expected ${String(actual)} ${negated ? "not " : ""}to be <= ${expected}`);
    },
    toBeCloseTo(expected: number, precision = 2) {
      const tol = Math.pow(10, -precision) / 2;
      check(
        typeof actual === "number" && Math.abs(actual - expected) < tol,
        `Expected ${String(actual)} ${negated ? "not " : ""}to be close to ${expected}`,
      );
    },
    toMatchObject(expected: Record<string, unknown>) {
      check(
        matchesSubset(actual, expected),
        `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to match object ${JSON.stringify(expected)}`,
      );
    },
    toHaveProperty(key: string, value?: unknown) {
      const present = isPlainObject(actual) && key in actual;
      const matched = arguments.length >= 2 ? present && matchesSubset((actual as Record<string, unknown>)[key], value) : present;
      check(matched, `Expected object ${negated ? "not " : ""}to have property ${JSON.stringify(key)}`);
    },
    toThrow(expected?: string | RegExp) {
      let threw = false;
      let errMsg = "";
      try {
        (actual as () => unknown)();
      } catch (err) {
        threw = true;
        errMsg = err instanceof Error ? err.message : String(err);
      }
      const matched =
        threw &&
        (expected === undefined
          ? true
          : typeof expected === "string"
            ? errMsg.includes(expected)
            : expected.test(errMsg));
      check(matched, `Expected function ${negated ? "not " : ""}to throw${expected ? ` matching ${String(expected)}` : ""}`);
    },
  };
}

export function expect(actual: unknown) {
  return {
    ...makeMatchers(actual, false),
    not: makeMatchers(actual, true),
  };
}

export function runCommandAsync(
  command: string,
  args: string[],
  options: { cwd?: string; env?: NodeJS.ProcessEnv } = {},
): Promise<{ exitCode: number; stdout: string; stderr: string }> {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, {
      cwd: options.cwd,
      env: options.env,
      stdio: ["ignore", "pipe", "pipe"],
    });
    const outChunks: Buffer[] = [];
    const errChunks: Buffer[] = [];
    child.stdout.on("data", (chunk: Buffer) => outChunks.push(chunk));
    child.stderr.on("data", (chunk: Buffer) => errChunks.push(chunk));
    child.on("error", reject);
    child.on("close", (code) => {
      resolve({
        exitCode: code ?? 1,
        stdout: Buffer.concat(outChunks).toString("utf8"),
        stderr: Buffer.concat(errChunks).toString("utf8"),
      });
    });
  });
}

export function runCommandSync(
  command: string,
  args: string[],
  options: { cwd?: string; env?: NodeJS.ProcessEnv } = {},
): { exitCode: number; stdout: string; stderr: string } {
  const res = spawnSync(command, args, {
    cwd: options.cwd,
    env: options.env,
    encoding: "utf8",
  });
  return {
    exitCode: res.status ?? 1,
    stdout: res.stdout ?? "",
    stderr: res.stderr ?? "",
  };
}

export interface FixtureHttpServer {
  port: number;
  close(): Promise<void>;
}

export function startFixtureServer(
  handler: (pathname: string) => { status?: number; body: string | Buffer } | null,
): Promise<FixtureHttpServer> {
  return new Promise((resolve, reject) => {
    const server: Server = createServer((req, res) => {
      const pathname = new URL(req.url ?? "/", "http://127.0.0.1").pathname;
      const reply = handler(pathname);
      if (!reply) {
        res.statusCode = 404;
        res.end("not found");
        return;
      }
      res.statusCode = reply.status ?? 200;
      res.end(reply.body);
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") {
        reject(new Error("failed to bind fixture HTTP server"));
        return;
      }
      resolve({
        port: addr.port,
        close: () =>
          new Promise<void>((done) => {
            server.close(() => done());
          }),
      });
    });
  });
}

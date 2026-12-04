import { collectSnapshot, type SnapshotBuildOptions, type SystemSnapshot } from "./collector";
import { defaultHistoryDbPath, type HistoryQuery, type HistorySample } from "./history-store";
import { cloneDashboardSettings, normalizeDashboardSettings } from "./settings";
import { TINYTOP_DASHBOARD_CAPABILITIES, versionMetadata } from "./version";

const DEFAULT_HOST = "127.0.0.1";
const DEFAULT_PORT = 4274;
const DEFAULT_WRITER_HOST = "127.0.0.1";
const DEFAULT_WRITER_PORT = 4276;
const MAX_REQUEST_BODY_BYTES = 256 * 1024;
const PUBLIC_DIR = new URL("../agent/assets/dashboard", import.meta.url).pathname;
const ECHARTS_VENDOR = new URL("../agent/assets/dashboard/vendor/echarts.min.js", import.meta.url).pathname;

type SnapshotResult = {
  snapshot: SystemSnapshot;
  currentProcStatText: string;
};

type FetchHandlerOptions = {
  publicDir: string;
  collect?: (previousProcStatText?: string, options?: SnapshotBuildOptions) => Promise<SnapshotResult>;
  readHistory?: (query: HistoryQuery) => Promise<HistorySample[]> | HistorySample[];
  writerFetch?: (pathnameWithSearch: string) => Promise<Response>;
};

const contentTypes = new Map<string, string>([
  ["html", "text/html; charset=utf-8"],
  ["css", "text/css; charset=utf-8"],
  ["js", "text/javascript; charset=utf-8"],
  ["svg", "image/svg+xml"],
  ["json", "application/json; charset=utf-8"],
]);

function jsonError(message: string, status: number): Response {
  return Response.json({ error: message }, { status });
}

function contentTypeFor(pathname: string): string {
  const extension = pathname.split(".").pop() ?? "";
  return contentTypes.get(extension) ?? "application/octet-stream";
}

function staticFileName(pathname: string): string | null {
  if (pathname === "/") return "index.html";
  if (pathname === "/embed") return "index.html";
  if (pathname === "/index.html") return "index.html";
  if (pathname === "/favicon.svg") return "favicon.svg";
  if (pathname === "/styles.css") return "styles.css";
  if (pathname === "/app.js") return "app.js";
  if (pathname === "/ladder-rules.js") return "ladder-rules.js";
  return null;
}

class RequestBodyTooLargeError extends Error {
  constructor() {
    super(`Request body exceeds the ${MAX_REQUEST_BODY_BYTES}-byte limit`);
  }
}

async function readJsonBodyWithLimit(request: Request, maxBytes = MAX_REQUEST_BODY_BYTES): Promise<unknown> {
  const declared = request.headers.get("content-length");
  if (declared !== null) {
    const parsed = Number(declared);
    if (Number.isFinite(parsed) && parsed > maxBytes) {
      throw new RequestBodyTooLargeError();
    }
  }
  const bytes = new Uint8Array(await request.arrayBuffer());
  if (bytes.byteLength > maxBytes) {
    throw new RequestBodyTooLargeError();
  }
  return JSON.parse(new TextDecoder().decode(bytes));
}

function staticFilePath(pathname: string, publicDir: string): string | null {
  if (pathname === "/vendor/echarts.min.js") {
    return ECHARTS_VENDOR;
  }
  const fileName = staticFileName(pathname);
  return fileName ? `${publicDir}/${fileName}` : null;
}

function parseOptionalNumber(value: string | null): number | undefined {
  if (value === null) return undefined;
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed : undefined;
}

function historyQueryFromUrl(url: URL): HistoryQuery {
  const windowSeconds = parseOptionalNumber(url.searchParams.get("window_seconds"));
  const explicitSinceMs = parseOptionalNumber(url.searchParams.get("since_ms"));
  const sinceMs = explicitSinceMs ?? (windowSeconds ? Date.now() - windowSeconds * 1000 : undefined);

  return {
    sinceMs,
    untilMs: parseOptionalNumber(url.searchParams.get("until_ms")),
    limit: parseOptionalNumber(url.searchParams.get("limit")),
  };
}

function legacyDaemonMetadata(url: URL) {
  return {
    os: process.platform,
    arch: process.arch,
    install: {
      executable: process.execPath,
      workingDirectory: process.cwd(),
    },
    bind: {
      host: url.hostname,
      port: Number(url.port || DEFAULT_PORT),
    },
    storage: {
      sqlitePath: defaultHistoryDbPath(),
    },
  };
}

// Reject any byte that is illegal inside an HTTP header value (control chars,
// including CR/LF). Mirrors the Rust HeaderValue::from_str validation so both
// runtimes fail closed to `'self'` on the same inputs (D2).
// eslint-disable-next-line no-control-regex
const INVALID_HEADER_VALUE = /[\u0000-\u001f\u007f]/;

function embedFrameAncestors(): string {
  const configured = process.env.TINYTOP_EMBED_FRAME_ANCESTORS?.trim();
  if (!configured || INVALID_HEADER_VALUE.test(configured)) return "'self'";
  return configured;
}

function staticResponseHeaders(pathname: string, filePath: string): HeadersInit {
  const headers: Record<string, string> = {
    "content-type": contentTypeFor(filePath),
    "cache-control": "no-store",
  };

  if (pathname === "/embed") {
    headers["content-security-policy"] = `frame-ancestors ${embedFrameAncestors()}`;
  } else if (pathname === "/" || pathname === "/index.html") {
    // The top-level dashboard HTML cannot be framed by another origin (D1).
    // `/embed` above keeps its operator-configurable ancestors.
    headers["content-security-policy"] = "frame-ancestors 'self'";
  }

  return headers;
}

async function copyJsonResponse(response: Response): Promise<Response> {
  return new Response(await response.text(), {
    status: response.status,
    headers: {
      "content-type": response.headers.get("content-type") ?? "application/json; charset=utf-8",
      "cache-control": "no-store",
    },
  });
}

async function collectorVersion(writerFetch: FetchHandlerOptions["writerFetch"]): Promise<unknown> {
  if (!writerFetch) return undefined;

  try {
    const response = await writerFetch("/version");
    if (!response.ok) {
      return { status: "error", error: `collector version failed with HTTP ${response.status}` };
    }
    return await response.json();
  } catch (error) {
    return {
      status: "error",
      error: error instanceof Error ? error.message : "collector version failed",
    };
  }
}

const DEFAULT_WRITER_FETCH_ATTEMPTS = 10;
const DEFAULT_WRITER_RETRY_DELAY_MS = 100;
// Per-attempt ceiling: a stalled writer connection (accepted socket, no response)
// must fail this attempt instead of hanging the dashboard route forever (M3).
const DEFAULT_WRITER_FETCH_TIMEOUT_MS = 3000;

type WriterFetchOptions = {
  attempts?: number;
  retryDelayMs?: number;
  timeoutMs?: number;
};

async function fetchWriterWithRetry(
  writerBaseUrl: string,
  pathnameWithSearch: string,
  options: WriterFetchOptions = {},
): Promise<Response> {
  const url = new URL(pathnameWithSearch, writerBaseUrl);
  const attempts = options.attempts ?? DEFAULT_WRITER_FETCH_ATTEMPTS;
  const retryDelayMs = options.retryDelayMs ?? DEFAULT_WRITER_RETRY_DELAY_MS;
  const timeoutMs = options.timeoutMs ?? DEFAULT_WRITER_FETCH_TIMEOUT_MS;
  let lastError: unknown;

  for (let attempt = 0; attempt < attempts; attempt += 1) {
    try {
      // AbortSignal.timeout rejects the fetch with a TimeoutError once the budget
      // elapses, so a hung attempt is retried (or surfaced) instead of blocking.
      return await globalThis.fetch(url, { signal: AbortSignal.timeout(timeoutMs) });
    } catch (error) {
      lastError = error;
      await Bun.sleep(retryDelayMs);
    }
  }

  throw lastError instanceof Error ? lastError : new Error("collector process is unavailable");
}

export const __testing = { fetchWriterWithRetry };

export function createFetchHandler(options: FetchHandlerOptions): (request: Request) => Promise<Response> {
  let previousProcStatText: string | undefined;
  let dashboardSettings = cloneDashboardSettings();

  return async function handleRequest(request: Request): Promise<Response> {
    const url = new URL(request.url);

    if (url.pathname === "/api/settings") {
      if (request.method === "GET") {
        return Response.json(cloneDashboardSettings(dashboardSettings), {
          headers: {
            "cache-control": "no-store",
          },
        });
      }

      if (request.method === "PUT") {
        try {
          dashboardSettings = normalizeDashboardSettings(await readJsonBodyWithLimit(request));
          return Response.json(cloneDashboardSettings(dashboardSettings), {
            headers: {
              "cache-control": "no-store",
            },
          });
        } catch (error) {
          if (error instanceof RequestBodyTooLargeError) {
            return jsonError(error.message, 413);
          }
          const message = error instanceof Error ? error.message : "settings update failed";
          return jsonError(message, 400);
        }
      }

      return jsonError("Settings supports only GET and PUT", 405);
    }

    if (request.method !== "GET") {
      return jsonError("Only GET requests are supported", 405);
    }

    if (url.pathname === "/health") {
      return Response.json(await versionMetadata({
        runtime: "legacy-bun",
        component: "dashboard",
        dashboard: "legacy",
        capabilities: TINYTOP_DASHBOARD_CAPABILITIES,
        collector: await collectorVersion(options.writerFetch),
        daemon: legacyDaemonMetadata(url),
      }), {
        headers: {
          "cache-control": "no-store",
        },
      });
    }

    if (url.pathname === "/api/version") {
      return Response.json(await versionMetadata({
        runtime: "legacy-bun",
        component: "dashboard",
        dashboard: "legacy",
        capabilities: TINYTOP_DASHBOARD_CAPABILITIES,
        collector: await collectorVersion(options.writerFetch),
        daemon: legacyDaemonMetadata(url),
      }), {
        headers: {
          "cache-control": "no-store",
        },
      });
    }

    if (url.pathname === "/api/snapshot") {
      try {
        if (options.writerFetch) {
          return copyJsonResponse(await options.writerFetch("/snapshot/latest"));
        }

        if (!options.collect) return jsonError("Snapshot provider is not configured", 503);
        const result = await options.collect(previousProcStatText, {
          includeContainerMounts: dashboardSettings.filesystems.includeContainerMounts,
        });
        previousProcStatText = result.currentProcStatText;
        return Response.json(result.snapshot, {
          headers: {
            "cache-control": "no-store",
          },
        });
      } catch (error) {
        const message = error instanceof Error ? error.message : "snapshot collection failed";
        return jsonError(message, 500);
      }
    }

    if (url.pathname === "/api/history") {
      try {
        if (options.writerFetch) {
          return copyJsonResponse(await options.writerFetch(`/history${url.search}`));
        }

        if (!options.readHistory) return jsonError("History provider is not configured", 503);
        const samples = await options.readHistory(historyQueryFromUrl(url));
        return Response.json(
          { samples },
          {
            headers: {
              "cache-control": "no-store",
            },
          },
        );
      } catch (error) {
        const message = error instanceof Error ? error.message : "history query failed";
        return jsonError(message, 500);
      }
    }

    if (url.pathname.startsWith("/api/")) {
      return jsonError("API route not found", 404);
    }

    const filePath = staticFilePath(url.pathname, options.publicDir);
    if (!filePath) {
      return jsonError("Not found", 404);
    }

    return new Response(Bun.file(filePath), {
      headers: staticResponseHeaders(url.pathname, filePath),
    });
  };
}

export function startServer(): { url: string; stop(force?: boolean): void } {
  const port = Number(process.env.PORT ?? DEFAULT_PORT);
  const hostname = process.env.HOST ?? DEFAULT_HOST;
  const writerBaseUrl =
    process.env.HISTORY_WRITER_URL ?? `http://${process.env.HISTORY_WRITER_HOST ?? DEFAULT_WRITER_HOST}:${process.env.HISTORY_WRITER_PORT ?? DEFAULT_WRITER_PORT}`;
  const writerProcess =
    process.env.HISTORY_WRITER_URL || process.env.TINYTOP_DISABLE_WRITER_SPAWN === "1"
      ? null
      : Bun.spawn(["bun", "run", new URL("../legacy/bun-collector.ts", import.meta.url).pathname], {
          stdout: "inherit",
          stderr: "inherit",
          env: {
            ...process.env,
            HISTORY_WRITER_HOST: process.env.HISTORY_WRITER_HOST ?? DEFAULT_WRITER_HOST,
            HISTORY_WRITER_PORT: process.env.HISTORY_WRITER_PORT ?? String(DEFAULT_WRITER_PORT),
          },
        });
  const fetchHandler = createFetchHandler({
    publicDir: PUBLIC_DIR,
    writerFetch: (pathnameWithSearch) => fetchWriterWithRetry(writerBaseUrl, pathnameWithSearch),
  });

  const server = Bun.serve({
    hostname,
    port,
    fetch: fetchHandler,
  });

  console.log(`TinyTop listening on ${server.url}`);
  return {
    url: String(server.url),
    stop(force?: boolean) {
      server.stop(force);
      writerProcess?.kill();
    },
  };
}

async function runCheck(): Promise<void> {
  const { snapshot } = await collectSnapshot();
  console.log(
    JSON.stringify(
      {
        status: "ok",
        runtime: snapshot.identity.runtime.kind,
        hostname: snapshot.identity.hostname,
        cpuPercent: snapshot.cpu.usagePercent,
        memoryPercent: snapshot.memory.usedPercent,
      },
      null,
      2,
    ),
  );
}

if (process.argv[1]?.endsWith("src/server.ts")) {
  if (process.argv.includes("--check")) {
    await runCheck();
  } else {
    startServer();
  }
}

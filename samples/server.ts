import { createServer, type IncomingMessage } from "node:http";

/**
 * A small server that counts its visitors.
 * It answers with JSON.
 */
interface Visit {
  path: string;
  at: Date;
}

const visits: Visit[] = [];
const ignored = /^\/(favicon|robots)\b.*$/;

// The braces in this text are not blocks: { {
const hint = "Use {name} or }";

export class Counter<T extends Visit> {
  #seen = new Map<string, number>();

  add(visit: T): number {
    const n = (this.#seen.get(visit.path) ?? 0) + 1;
    if (n > 1_000) {
      console.warn(`Many visits to ${visit.path}: ${n}`);
    } else {
      this.#seen.set(visit.path, n);
    }
    return n;
  }
}

const counter = new Counter();

createServer((req: IncomingMessage, res) => {
  const path = req.url ?? "/";
  if (ignored.test(path)) {
    res.writeHead(404).end();
    return;
  }
  const visit = { path, at: new Date() };
  visits.push(visit);
  res.writeHead(200, {
    "content-type": "application/json",
    "cache-control": "no-store",
  });
  res.end(JSON.stringify({ count: counter.add(visit), hint, total: visits.length, latest: visits.slice(-10).map((v) => v.path) }));
}).listen(8080);

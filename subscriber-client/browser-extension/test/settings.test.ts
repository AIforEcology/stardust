import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";

// Minimal chrome.storage.local and fetch stand-ins for settings.ts.
const store: Record<string, unknown> = {};
(globalThis as unknown as { chrome: unknown }).chrome = {
  storage: {
    local: {
      get: async (keys: string | string[]) => Object.fromEntries((Array.isArray(keys) ? keys : [keys]).filter((k) => k in store).map((k) => [k, store[k]])),
      set: async (o: Record<string, unknown>) => void Object.assign(store, o),
      remove: async (k: string) => void delete store[k],
    },
  },
};

const { coreFetch, KeyRevokedError, postEvent } = await import("../src/settings.ts");

let calls: string[] = [];
let bodies: Record<string, unknown>[] = [];
let respond: (path: string, auth: string | null) => Response;
globalThis.fetch = (async (url: string, init?: RequestInit) => {
  const path = new URL(url).pathname;
  const auth = new Headers(init?.headers).get("authorization");
  calls.push(`${init?.method ?? "GET"} ${path} ${auth ?? "-"}`);
  if (typeof init?.body === "string") bodies.push(JSON.parse(init.body));
  return respond(path, auth);
}) as typeof fetch;

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
let n = 0;
const install = () => json(200, { key: `sdk_k${++n}`, user_id: `user-${n}` });

beforeEach(() => {
  for (const k of Object.keys(store)) delete store[k];
  store.apiBase = "https://core.example";
  calls = [];
  bodies = [];
  n = 0;
});

test("a revoked key is not replaced: no re-registration, KeyRevokedError", async () => {
  respond = (path) => (path === "/v1/installs" ? install() : json(401, { reason: "unauthorized", key_revoked: true }));
  await assert.rejects(coreFetch("/v1/summary"), KeyRevokedError);
  assert.deepEqual(calls, ["POST /v1/installs -", "GET /v1/summary Bearer sdk_k1"]);
  assert.deepEqual(store["auth:https://core.example"], { key: "sdk_k1", userId: "user-1" }, "the revoked key is kept, not swapped");
});

test("an unknown key (Core was reset) re-registers once and retries", async () => {
  respond = (path, auth) => (path === "/v1/installs" ? install() : auth === "Bearer sdk_k1" ? json(401, { reason: "unauthorized" }) : json(200, { events: 0 }));
  const { r, userId } = await coreFetch("/v1/summary");
  assert.equal(r.status, 200);
  assert.equal(userId, "user-2");
  assert.deepEqual(calls, ["POST /v1/installs -", "GET /v1/summary Bearer sdk_k1", "POST /v1/installs -", "GET /v1/summary Bearer sdk_k2"]);
});

test("a second 401 after re-registering is returned, not retried forever", async () => {
  respond = (path) => (path === "/v1/installs" ? install() : json(401, { reason: "unauthorized" }));
  const { r } = await coreFetch("/v1/summary");
  assert.equal(r.status, 401);
  assert.equal(calls.length, 4);
});

// Core's auth.pin: a keyed event naming another user is refused; one naming none takes the key's user.
const keyUser: Record<string, string> = {};
const pinned = (auth: string | null, body: Record<string, unknown>) => {
  const owner = auth ? keyUser[auth.slice("Bearer ".length)] : undefined;
  if (owner && body.user_id != null && body.user_id !== owner) return json(403, { reason: "forbidden_scope" });
  return json(200, { user_id: body.user_id ?? owner, indicator_code: "A1" });
};
const event = { source_layer: "browser_ext", provider: "anthropic", model: "m", timestamp: "2026-12-01T10:00:00+00:00", tokens_in: 1, tokens_out: 1 } as const;

test("after Core forgets the key, the retried event is sent without the old user_id and accepted", async () => {
  let reset = false;
  respond = (path, auth) => {
    if (path === "/v1/installs") {
      const r = install();
      keyUser[`sdk_k${n}`] = `user-${n}`;
      return r;
    }
    if (reset && auth === "Bearer sdk_k1") return json(401, { reason: "unauthorized" });
    return pinned(auth, bodies.at(-1)!);
  };
  // First event registers as user-1.
  assert.equal((await postEvent({ ...event, user_id: "stale-local-id" })).status, 200);
  reset = true; // Core is reset: it no longer knows sdk_k1.
  const r = await postEvent(event);
  assert.equal(r.status, 200);
  assert.equal(((await r.json()) as { user_id: string }).user_id, "user-2");
  assert.deepEqual(calls, ["POST /v1/installs -", "POST /v1/events Bearer sdk_k1", "POST /v1/events Bearer sdk_k1", "POST /v1/installs -", "POST /v1/events Bearer sdk_k2"]);
  for (const b of bodies) assert.equal("user_id" in b, false, "a keyed event names no user");
});

test("an event on a revoked key stops without re-registering", async () => {
  respond = (path) => (path === "/v1/installs" ? install() : json(401, { reason: "unauthorized", key_revoked: true }));
  await assert.rejects(postEvent(event), KeyRevokedError);
  assert.deepEqual(calls, ["POST /v1/installs -", "POST /v1/events Bearer sdk_k1"]);
});

test("a keyless local Core gets the local userId on events", async () => {
  store.userId = "local-user";
  respond = (path) => (path === "/v1/installs" ? json(404, {}) : json(200, { indicator_code: "A1" }));
  assert.equal((await postEvent({ ...event, user_id: "ignored" })).status, 200);
  assert.deepEqual(calls, ["POST /v1/installs -", "POST /v1/events -"]);
  assert.equal(bodies[0].user_id, "local-user");
});

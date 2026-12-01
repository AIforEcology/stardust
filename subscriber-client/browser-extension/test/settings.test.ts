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

const { coreFetch, getCredentials, KeyRevokedError, sendEvent } = await import("../src/settings.ts");

let calls: string[] = [];
let bodies: Record<string, unknown>[] = [];
let respond: (path: string, auth: string | null, body?: Record<string, unknown>) => Response;
globalThis.fetch = (async (url: string, init?: RequestInit) => {
  const path = new URL(url).pathname;
  const auth = new Headers(init?.headers).get("authorization");
  calls.push(`${init?.method ?? "GET"} ${path} ${auth ?? "-"}`);
  const body = typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : undefined;
  if (body && path === "/v1/events") bodies.push(body);
  return respond(path, auth, body);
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

// Events through sendEvent, against a stand-in for Core's auth.pin: a keyed event is recorded under
// the key's user, and an event naming another user is refused with 403.
const EVENT = { source_layer: "browser_ext", provider: "anthropic", model: "claude-opus-5-5", timestamp: "2026-12-01T12:00:00.000-08:00", tokens_in: 8, tokens_out: 300, tokens_estimated: true } as const;
const keyUsers: Record<string, string> = {};
function core(known: (auth: string) => boolean) {
  return (path: string, auth: string | null, body?: Record<string, unknown>) => {
    if (path === "/v1/installs") {
      const r = install();
      keyUsers[`Bearer sdk_k${n}`] = `user-${n}`;
      return r;
    }
    if (!auth || !known(auth)) return json(401, { reason: "unauthorized" });
    const user = keyUsers[auth];
    if (body?.user_id != null && body.user_id !== user) return json(403, { reason: "forbidden_scope" });
    return json(200, { ...body, user_id: user });
  };
}

test("an event retried after Core was reset lands under the new user instead of being refused", async () => {
  // Core forgot sdk_k1 (it was reset); it knows sdk_k2 once the install registers again.
  respond = core((auth) => auth !== "Bearer sdk_k1");
  store["auth:https://core.example"] = { key: "sdk_k1", userId: "user-1" };
  n = 1;
  keyUsers["Bearer sdk_k1"] = "user-1";
  const r = await sendEvent(EVENT);
  assert.equal(r.status, 200, "before the fix, the retry still named user-1 and Core answered 403");
  assert.equal(((await r.json()) as { user_id: string }).user_id, "user-2");
  assert.deepEqual(calls, ["POST /v1/events Bearer sdk_k1", "POST /v1/installs -", "POST /v1/events Bearer sdk_k2"]);
  assert.ok(bodies.every((b) => !("user_id" in b)), "a keyed event names no user");
});

test("a Core that issues no keys gets the local id on events", async () => {
  respond = (path, _auth, body) => (path === "/v1/installs" ? json(404, {}) : json(200, { ...body }));
  store.userId = "local-123";
  const r = await sendEvent(EVENT);
  assert.equal(r.status, 200);
  assert.equal(bodies[0].user_id, "local-123");
  assert.deepEqual(calls, ["POST /v1/installs -", "POST /v1/events -"]);
});

test("an event with a revoked key stops without registering again", async () => {
  store["auth:https://core.example"] = { key: "sdk_k1", userId: "user-1" };
  respond = () => json(401, { reason: "unauthorized", key_revoked: true });
  await assert.rejects(sendEvent(EVENT), KeyRevokedError);
  assert.deepEqual(calls, ["POST /v1/events Bearer sdk_k1"]);
});

test("the popup and the service worker registering at once make one install, and events land under it", async () => {
  respond = core(() => true);
  // The popup asks for its totals while the first event is being sent; neither finds a key yet.
  const [creds, r] = await Promise.all([getCredentials("https://core.example"), sendEvent(EVENT)]);
  assert.equal(calls.filter((c) => c.startsWith("POST /v1/installs")).length, 1, "one registration");
  assert.equal(((await r.json()) as { user_id: string }).user_id, creds.userId, "the event is under the user the popup shows");
});

test("two requests that both find Core was reset register once", async () => {
  respond = core((auth) => auth !== "Bearer sdk_k1");
  store["auth:https://core.example"] = { key: "sdk_k1", userId: "user-1" };
  n = 1;
  const [a, b] = await Promise.all([sendEvent(EVENT), sendEvent(EVENT)]);
  assert.deepEqual([a.status, b.status], [200, 200]);
  assert.equal(calls.filter((c) => c.startsWith("POST /v1/installs")).length, 1, "the second doesn't throw away the first's new key");
  assert.deepEqual(store["auth:https://core.example"], { key: "sdk_k2", userId: "user-2" });
});

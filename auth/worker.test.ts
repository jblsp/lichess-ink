import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { join } from "node:path";
import type { Env } from "./worker.ts";
import { after, test } from "node:test";
import { Miniflare, convertV4MiniflareOptions } from "miniflare";
import { PairingStore, route, type StoredAttempt } from "./protocol.ts";

const page = "https://lichess-ink.jblsp.com";
const relay = "https://lichess-ink-auth.example.workers.dev";
const modulesRoot = join(import.meta.dirname, "../target/auth");
const worker = new Miniflare(
  convertV4MiniflareOptions({
    name: "lichess-ink-auth",
    modules: ["worker.js", "protocol.js", "origin.js"].map((name) => ({
      type: "ESModule",
      path: join(modulesRoot, name),
    })),
    modulesRoot,
    compatibilityDate: "2026-12-28",
    durableObjects: { PAIRINGS: { className: "Pairing", useSQLite: true } },
    bindings: {
      PAGE_ORIGIN: page,
      RELAY_ORIGIN: relay,
      CLIENT_ID: "lichess-ink.jblsp.com",
    },
    ratelimits: {
      START_LIMIT: { namespace_id: "1", simple: { limit: 20, period: 60 } },
    },
  }),
);
after(() => worker.dispose());

const claimSecret = "A".repeat(43);
const nonce = "N".repeat(43);
const challenge = "C".repeat(43);
const hash = createHash("sha256").update(claimSecret).digest("hex");
const dispatch = (
  path: string,
  init: Parameters<typeof worker.dispatchFetch>[1] = {},
) => worker.dispatchFetch(relay + path, { redirect: "manual", ...init });

async function create() {
  const response = await dispatch("/pairings", {
    method: "POST",
    body: JSON.stringify({ challenge, nonce, claim_hash: hash }),
  });
  assert.equal(response.status, 201);
  const data = await response.json();
  assert(
    data &&
      typeof data === "object" &&
      "expires_in" in data &&
      "redirect_uri" in data &&
      "pairing" in data &&
      typeof data.pairing === "string",
  );
  assert.equal(data.expires_in, 300);
  assert.equal(data.redirect_uri, relay + "/oauth/callback");
  return data.pairing;
}

const start = (pairing: string, origin = page) =>
  dispatch("/start", {
    method: "POST",
    headers: { Origin: origin },
    body: new URLSearchParams({ pairing }).toString(),
  });
const callback = (
  pairing: string,
  result: Record<string, string>,
  stateNonce = nonce,
) =>
  dispatch(
    "/oauth/callback?" +
      new URLSearchParams({ state: pairing + "." + stateNonce, ...result }),
  );
const claim = (pairing: string, secret = claimSecret, method = "POST") =>
  dispatch("/pairings/" + pairing, {
    method,
    headers: { Authorization: "Bearer " + secret },
  });

test("health check reports readiness without storing state", async () => {
  const response = await dispatch("/health");
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("Cache-Control"), "no-store");
  assert.deepEqual(await response.json(), { status: "ok" });
});

test("pairing and browser requests distinguish invalid, oversized and rate-limited input", async () => {
  const env: Env = {
    PAGE_ORIGIN: page,
    RELAY_ORIGIN: relay,
    CLIENT_ID: "lichess-ink.jblsp.com",
    START_LIMIT: { limit: async () => ({ success: true }) },
    get PAIRINGS(): never {
      throw new Error("Invalid requests must not reach storage");
    },
  };
  for (const path of ["/pairings", "/start"]) {
    const post = (body: BodyInit | undefined) =>
      route(
        new Request(relay + path, {
          method: "POST",
          headers: { Origin: page },
          body,
        }),
        env,
      );
    for (const body of [
      undefined,
      "{",
      "null",
      new Uint8Array([0xff]),
      "x".repeat(1024),
    ]) {
      assert.equal((await post(body)).status, 400);
    }
    assert.equal((await post("x".repeat(1025))).status, 413);
    env.START_LIMIT.limit = async () => ({ success: false });
    assert.equal((await post("x".repeat(1025))).status, 429);
    env.START_LIMIT.limit = async () => ({ success: true });
  }
});

function memoryStorage() {
  const records = new Map<string, StoredAttempt>();
  return {
    records,
    kv: {
      get: records.get.bind(records),
      put: records.set.bind(records),
      delete: records.delete.bind(records),
    },
    deleteAll: async () => records.clear(),
  };
}

test("failed alarm creation rolls back but rescheduling cannot undo an accepted callback", async () => {
  let now = 1000;
  const storage = memoryStorage();
  let alarm;
  let fail = true;
  const store = new PairingStore(
    {
      ...storage,
      async setAlarm(when) {
        if (fail) throw new Error("test storage failure");
        alarm = when;
      },
    },
    () => now,
  );
  const state = "0123456789." + nonce;
  const attempt = { challenge, state, claimHash: hash };
  await assert.rejects(store.create(attempt), /test storage failure/);
  assert.equal(store.start(), null);
  fail = false;
  assert(await store.create(attempt));
  fail = true;
  const response = await route(
    new Request(relay + "/oauth/callback?state=" + state + "&code=liu_test"),
    { PAIRINGS: { getByName: () => store } } as unknown as Env,
  );
  assert.equal(response.status, 303);
  assert.equal(alarm, now + 300_000);
  const saved = storage.records.get("attempt");
  assert(saved && !saved.used);
  assert.equal(saved.result?.status, "approved");
  assert.equal(saved.expires, now + 60_000);
  now += 60_000;
  assert.equal(store.claim([], false)[0], 410);
  await store.alarm();
  assert.equal(storage.records.size, 0);
});

test("malformed pairing fields and ambiguous callbacks cannot authorize a reader", async () => {
  for (const fields of [
    { challenge: [challenge] },
    { nonce: null },
    { claim_hash: hash.slice(1) },
  ]) {
    const response = await dispatch("/pairings", {
      method: "POST",
      body: JSON.stringify({ challenge, nonce, claim_hash: hash, ...fields }),
    });
    assert.equal(response.status, 400);
  }
  const pairing = await create();
  assert.equal((await callback(pairing, {})).status, 400);
  assert.equal(
    (await callback(pairing, { code: "liu_test", error: "access_denied" }))
      .status,
    400,
  );
  assert.deepEqual(await (await claim(pairing)).json(), { status: "pending" });
});

test("phone approval transfers only one code to its reader", async () => {
  const pairing = await create();
  assert.match(pairing, /^[0-9A-HJKMNP-TV-Z]{10}$/);
  assert.equal((await start(pairing, "https://example.test")).status, 403);
  const link = await start(
    (pairing.slice(0, 5) + "-" + pairing.slice(5)).toLowerCase(),
  );
  assert.equal(link.status, 303);
  const location = link.headers.get("Location");
  assert(location);
  const lichess = new URL(location);
  assert.equal(lichess.origin + lichess.pathname, "https://lichess.org/oauth");
  assert.equal(lichess.searchParams.get("client_id"), "lichess-ink.jblsp.com");
  assert.equal(
    lichess.searchParams.get("redirect_uri"),
    relay + "/oauth/callback",
  );
  assert.equal(lichess.searchParams.get("state"), pairing + "." + nonce);
  assert.equal(lichess.searchParams.get("code_challenge_method"), "S256");
  assert.equal(lichess.searchParams.get("code_challenge"), challenge);
  assert.equal(lichess.searchParams.has("scope"), false);
  assert.deepEqual(await (await claim(pairing)).json(), { status: "pending" });
  assert.equal(
    (await callback(pairing, { code: "not-this-pair" }, "X".repeat(43))).status,
    410,
  );
  const approved = await callback(pairing, { code: "liu_example" });
  assert.equal(approved.status, 303);
  const completion = approved.headers.get("Location");
  assert.equal(completion, "/oauth/complete");
  const completed = await dispatch(completion);
  assert.match(await completed.text(), /Approval received/);
  assert.equal((await claim(pairing, "B".repeat(43))).status, 401);
  assert.equal((await callback(pairing, { code: "liu_replay" })).status, 410);
  const results = await Promise.all([claim(pairing), claim(pairing)]);
  assert.deepEqual(results.map((result) => result.status).sort(), [200, 410]);
  const winner = results.find((result) => result.ok);
  assert(winner);
  assert.deepEqual(await winner.json(), {
    status: "approved",
    state: pairing + "." + nonce,
    code: "liu_example",
  });
  assert.equal((await start(pairing)).status, 410);
});

test("cancellation and denial close the pairing", async () => {
  const denied = await create();
  assert.equal(
    (await callback(denied, { error: "access_denied" })).status,
    303,
  );
  assert.deepEqual(await (await claim(denied)).json(), { status: "denied" });
  assert.equal((await claim(denied)).status, 410);

  const cancelled = await create();
  assert.equal((await claim(cancelled, "B".repeat(43), "DELETE")).status, 401);
  assert.deepEqual(
    await (await claim(cancelled, claimSecret, "DELETE")).json(),
    { status: "cancelled" },
  );
  assert.equal(
    (await callback(cancelled, { code: "liu_toolate" })).status,
    410,
  );
});

test("a lost claim response requires a fresh pairing, even after simultaneous callbacks", async () => {
  const pairing = await create();
  const replies = await Promise.all([
    callback(pairing, { code: "liu_first" }),
    callback(pairing, { code: "liu_second" }),
  ]);
  assert.deepEqual(replies.map((reply) => reply.status).sort(), [303, 410]);
  assert.equal((await claim(pairing)).status, 200); // Discard the body as if the connection dropped.
  assert.equal((await claim(pairing)).status, 410);
  assert.match(
    await (await dispatch("/oauth/complete")).text(),
    /start again on your reader/i,
  );
  assert.notEqual(await create(), pairing);
});

test("an expired pairing and an expired approval cannot be claimed", async () => {
  // Check the time windows through the same storage transitions without waiting for alarms.
  let now = 1000;
  const storage = memoryStorage();
  let alarm;
  const store = new PairingStore(
    {
      ...storage,
      setAlarm: async (when) => {
        alarm = when;
      },
    },
    () => now,
  );
  const attempt = { challenge, state: nonce, claimHash: hash };
  await store.create(attempt);
  assert.equal(alarm, now + 300_000);
  now = alarm;
  assert.equal(store.start(), null);
  assert.equal(await store.complete(nonce, { status: "denied" }), false);
  await store.alarm();
  assert.equal(storage.records.size, 0);
  await store.create(attempt);
  assert(
    await store.complete(nonce, {
      status: "approved",
      code: "liu_shortlived",
      state: nonce,
    }),
  );
  assert.equal(alarm, now + 60_000);
  now = alarm;
  assert.equal(store.claim([], false)[0], 410);
});

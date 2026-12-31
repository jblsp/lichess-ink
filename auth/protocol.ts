import type { Env } from "./worker.ts";
import { authOrigin } from "./origin.ts";

export type Attempt = { challenge: string; state: string; claimHash: string };
export type Result =
  { status: "denied" } | { status: "approved"; code: string; state: string };
export type StoredAttempt =
  | (Attempt & { expires: number; result?: Result; used?: false })
  | { expires: number; used: true };

type Claim =
  | [410, { status: "expired" }]
  | [401, { error: "unauthorized" }]
  | [200, Result | { status: "pending" | "cancelled" }];

interface Storage {
  kv: {
    get(key: string): StoredAttempt | undefined;
    put(key: string, value: StoredAttempt): void;
    delete(key: string): boolean;
  };
  setAlarm(when: number): Promise<void>;
  deleteAll(): Promise<void>;
}

const CODE_ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LIFETIME_MS = 5 * 60 * 1000;
const RESULT_MS = 60 * 1000;
const BASE64URL = /^[A-Za-z0-9_-]{43}$/;
const USER_CODE = /^[0-9A-HJKMNP-TV-Z]{10}$/;

export function newCode(random = crypto.getRandomValues(new Uint8Array(10))) {
  return Array.from(random, (byte) => CODE_ALPHABET[byte & 31]).join("");
}

function normalizeCode(value: string | null) {
  const code = (value ?? "").replaceAll("-", "").trim().toUpperCase();
  return USER_CODE.test(code) ? code : null;
}

function json(status: number, body: unknown) {
  return Response.json(body, {
    status,
    headers: { "Cache-Control": "no-store" },
  });
}

function page(status: number, message: string) {
  return new Response(
    `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><meta name="referrer" content="no-referrer"><title>Lichess Ink sign-in</title><p>${message}</p></html>`,
    {
      status,
      headers: {
        "Content-Type": "text/html; charset=utf-8",
        "Cache-Control": "no-store",
        "Referrer-Policy": "no-referrer",
        "Content-Security-Policy":
          "default-src 'none'; frame-ancestors 'none'; base-uri 'none'",
      },
    },
  );
}

async function readBody<T>(
  request: Request,
  parse: (text: string) => T,
): Promise<{ value: T; error?: never } | { error: 400 | 413; value?: never }> {
  if (!request.body) return { error: 400 };
  const reader = request.body.getReader();
  const buffer = new Uint8Array(1024);
  let offset = 0;
  for (;;) {
    const { value, done } = await reader.read();
    if (done) {
      try {
        const text = new TextDecoder("utf-8", { fatal: true }).decode(
          buffer.subarray(0, offset),
        );
        return { value: parse(text) };
      } catch {
        return { error: 400 };
      }
    }
    if (value.length > buffer.length - offset) {
      await reader.cancel();
      return { error: 413 };
    }
    buffer.set(value, offset);
    offset += value.length;
  }
}

async function hash(secret: string) {
  return Array.from(
    new Uint8Array(
      await crypto.subtle.digest("SHA-256", new TextEncoder().encode(secret)),
    ),
  );
}

function callback(env: Env) {
  return new URL("/oauth/callback", authOrigin(env.RELAY_ORIGIN)).href;
}

function binding(env: Env, code: string) {
  return env.PAIRINGS.getByName(code);
}

export async function route(request: Request, env: Env) {
  const url = new URL(request.url);
  const { method } = request;
  try {
    if (method === "GET" && url.pathname === "/health") {
      return json(200, { status: "ok" });
    }
    if (method === "POST" && url.pathname === "/pairings") {
      if (
        !(
          await env.START_LIMIT.limit({
            key: request.headers.get("CF-Connecting-IP") ?? "local",
          })
        ).success
      ) {
        return json(429, { error: "busy" });
      }
      const { value, error } = await readBody<unknown>(request, JSON.parse);
      if (error) return json(error, { error: "invalid" });
      if (
        !value ||
        typeof value !== "object" ||
        !("challenge" in value) ||
        !("nonce" in value) ||
        !("claim_hash" in value)
      )
        return json(400, { error: "invalid" });
      const { challenge, nonce, claim_hash: claimHash } = value;
      if (
        typeof challenge !== "string" ||
        !BASE64URL.test(challenge) ||
        typeof nonce !== "string" ||
        !BASE64URL.test(nonce) ||
        typeof claimHash !== "string" ||
        !/^[a-f0-9]{64}$/.test(claimHash)
      ) {
        return json(400, { error: "invalid" });
      }
      const redirectUri = callback(env);
      for (let attempt = 0; attempt < 3; attempt++) {
        const pairing = newCode();
        const state = `${pairing}.${nonce}`;
        if (
          await binding(env, pairing).create({ challenge, state, claimHash })
        ) {
          return json(201, {
            pairing,
            redirect_uri: redirectUri,
            client_id: env.CLIENT_ID,
            expires_in: 300,
          });
        }
      }
      return json(503, { error: "busy" });
    }

    if (method === "POST" && url.pathname === "/start") {
      if (request.headers.get("Origin") !== env.PAGE_ORIGIN)
        return page(403, "Open the sign-in page shown on your reader.");
      if (
        !(
          await env.START_LIMIT.limit({
            key: request.headers.get("CF-Connecting-IP") ?? "local",
          })
        ).success
      ) {
        return page(429, "Sign-in is busy. Try again in a minute.");
      }
      const { value: code, error } = await readBody(request, (text) =>
        normalizeCode(new URLSearchParams(text).get("pairing")),
      );
      if (!code)
        return page(
          error ?? 400,
          "Invalid pairing code. Start again on your reader.",
        );
      const attempt = await binding(env, code).start();
      if (!attempt)
        return page(
          410,
          "This pairing has expired or already finished. Start again on your reader.",
        );
      const authorize = new URL("https://lichess.org/oauth");
      authorize.search = new URLSearchParams({
        response_type: "code",
        client_id: env.CLIENT_ID,
        redirect_uri: callback(env),
        code_challenge_method: "S256",
        code_challenge: attempt.challenge,
        state: attempt.state,
      }).toString();
      return new Response(null, {
        status: 303,
        headers: {
          Location: authorize.href,
          "Cache-Control": "no-store",
          "Referrer-Policy": "no-referrer",
        },
      });
    }

    if (method === "GET" && url.pathname === "/oauth/callback") {
      const state = url.searchParams.get("state") ?? "";
      const [pairing = "", nonce = "", extra] = state.split(".");
      if (
        extra !== undefined ||
        !USER_CODE.test(pairing) ||
        !BASE64URL.test(nonce)
      ) {
        return page(
          400,
          "This sign-in request is invalid. Start again on your reader.",
        );
      }
      const code = url.searchParams.get("code");
      const denied = url.searchParams.get("error") === "access_denied";
      let result: Result;
      if (denied && code === null) {
        result = { status: "denied" };
      } else if (!denied && code && /^[A-Za-z0-9_-]{1,512}$/.test(code)) {
        result = { status: "approved", code, state };
      } else {
        return page(
          400,
          "Lichess could not complete sign-in. Start again on your reader.",
        );
      }
      if (!(await binding(env, pairing).complete(state, result))) {
        return page(
          410,
          "This pairing has expired or already finished. Start again on your reader.",
        );
      }
      return new Response(null, {
        status: 303,
        headers: {
          Location: denied
            ? "/oauth/complete?result=denied"
            : "/oauth/complete",
          "Cache-Control": "no-store",
          "Referrer-Policy": "no-referrer",
        },
      });
    }

    if (method === "GET" && url.pathname === "/oauth/complete") {
      return page(
        200,
        url.searchParams.get("result") === "denied"
          ? "Sign-in cancelled. Return to your reader."
          : "Approval received. Check your reader to finish sign-in. If the connection was interrupted, start again on your reader.",
      );
    }

    const pairing = /^\/pairings\/([0-9A-Z]{10})$/.exec(url.pathname)?.[1];
    if (
      pairing &&
      USER_CODE.test(pairing) &&
      (method === "POST" || method === "DELETE")
    ) {
      const secret = /^Bearer ([A-Za-z0-9_-]{43})$/.exec(
        request.headers.get("Authorization") ?? "",
      )?.[1];
      if (!secret) return json(401, { error: "unauthorized" });
      const digest = await hash(secret);
      const [status, result] = await binding(env, pairing).claim(
        digest,
        method === "DELETE",
      );
      // Cloudflare RPC types widen tuples to arrays. Keep the existing wire format.
      if (typeof status !== "number")
        return json(503, { error: "unavailable" });
      return json(status, result);
    }
    return json(404, { error: "not_found" });
  } catch {
    // Callback URLs and request bodies must never reach diagnostic logs.
    return json(503, { error: "unavailable" });
  }
}

// One SQLite-backed object per pairing. Critical transitions are synchronous
// storage operations so two callbacks or claims cannot win the same race.
export class PairingStore {
  private readonly storage: Storage;
  private readonly now: () => number;
  private readonly kv: Storage["kv"];

  constructor(storage: Storage, now = Date.now) {
    this.storage = storage;
    this.now = now;
    this.kv = storage.kv;
  }

  async create({ challenge, state, claimHash }: Attempt) {
    if (this.kv.get("attempt")) return false;
    const expires = this.now() + LIFETIME_MS;
    this.kv.put("attempt", { challenge, state, claimHash, expires });
    try {
      await this.storage.setAlarm(expires);
    } catch (error) {
      this.kv.delete("attempt");
      throw error;
    }
    return true;
  }

  start() {
    const attempt = this.kv.get("attempt");
    if (
      !attempt ||
      attempt.expires <= this.now() ||
      attempt.used ||
      attempt.result
    )
      return null;
    return { challenge: attempt.challenge, state: attempt.state };
  }

  async complete(state: string, result: Result) {
    const attempt = this.kv.get("attempt");
    const now = this.now();
    if (
      !attempt ||
      attempt.expires <= now ||
      attempt.used ||
      attempt.result ||
      attempt.state !== state
    ) {
      return false;
    }
    const expires = Math.min(attempt.expires, now + RESULT_MS);
    this.kv.put("attempt", { ...attempt, result, expires });
    if (expires < attempt.expires) {
      try {
        await this.storage.setAlarm(expires);
      } catch {
        // claim() enforces the stored expiry. The creation alarm still cleans up.
      }
    }
    return true;
  }

  claim(digest: number[], cancel: boolean): Claim {
    const attempt = this.kv.get("attempt");
    if (!attempt || attempt.expires <= this.now() || attempt.used)
      return [410, { status: "expired" }];
    const expected = Uint8Array.from(attempt.claimHash.match(/../g)!, (value) =>
      Number.parseInt(value, 16),
    );
    if (!crypto.subtle.timingSafeEqual(expected, Uint8Array.from(digest)))
      return [401, { error: "unauthorized" }];
    const result = cancel ? ({ status: "cancelled" } as const) : attempt.result;
    if (!result) return [200, { status: "pending" }];
    this.kv.put("attempt", { used: true, expires: attempt.expires });
    return [200, result];
  }

  async alarm() {
    await this.storage.deleteAll();
  }
}

import { DurableObject } from "cloudflare:workers";
import { PairingStore, route, type Attempt, type Result } from "./protocol.ts";

export interface Env {
  PAGE_ORIGIN: string;
  RELAY_ORIGIN: string;
  CLIENT_ID: string;
  PAIRINGS: DurableObjectNamespace<Pairing>;
  START_LIMIT: RateLimit;
}

export class Pairing extends DurableObject<Env> {
  private readonly store = new PairingStore(this.ctx.storage);

  create(attempt: Attempt) {
    return this.store.create(attempt);
  }
  start() {
    return this.store.start();
  }
  complete(state: string, result: Result) {
    return this.store.complete(state, result);
  }
  claim(digest: number[], cancel: boolean) {
    return this.store.claim(digest, cancel);
  }
  alarm() {
    return this.store.alarm();
  }
}

export default { fetch: route } satisfies ExportedHandler<Env>;

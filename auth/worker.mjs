import {DurableObject} from "cloudflare:workers";
import {PairingStore, route} from "./protocol.mjs";

export class Pairing extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.store = new PairingStore(ctx.storage);
  }

  create(attempt) { return this.store.create(attempt); }
  start() { return this.store.start(); }
  complete(state, result) { return this.store.complete(state, result); }
  claim(digest, cancel) { return this.store.claim(digest, cancel); }
  alarm() { return this.store.alarm(); }
}

export default {fetch: route};

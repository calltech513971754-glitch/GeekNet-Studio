// The part of GeekNet Studio that runs on Cloudflare: the makers' screen of all studios, and the
// room in which a remote guest and a studio find each other. No picture and no sound passes here.
import { DurableObject } from "cloudflare:workers";
import officePage from "./page/office.html";
import officeScript from "./page/office.js";
import guestPage from "./page/guest.html";
import guestScript from "./page/guest.js";
import style from "./page/style.css";
import qr from "./page/qr.js";

const BEAT_SECONDS = 300;           // how often a studio says that it is there
const NEW_STUDIOS = 200;            // that nobody approved yet
const FORGET_NEW = 30 * 86400;      // seconds
const SESSION_SECONDS = 12 * 3600;
const COOKIE = "__Host-office";
const STUDIO = /^GS(-[0-9A-HJKMNP-TV-Z]{4}){3}$/;
const ROOM = /^[A-Za-z0-9_-]{22,64}$/;
const FAULTS = ["camera", "stream", "disk", "slow", "hot", "update", "error"];
const MAX_MESSAGE = 60_000;
const WAITING_GUESTS = 5;

const FILES = {
  "/": [officePage, "text/html"], "/office.js": [officeScript, "text/javascript"], "/style.css": [style, "text/css"],
  "/qr.js": [qr, "text/javascript"], "/guest.js": [guestScript, "text/javascript"],
};

const now = () => Math.floor(Date.now() / 1000);
const hex = (bytes) => [...new Uint8Array(bytes)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
const digest = async (words) => hex(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(words)));
const same = (one, other) => one.length === other.length && crypto.subtle.timingSafeEqual(new TextEncoder().encode(one), new TextEncoder().encode(other));
const text = (value, most) => (typeof value === "string" ? value.replace(/[\p{Cc}\p{Cf}]/gu, "").trim().slice(0, most) : "");

class Refused extends Error {
  constructor(code, status = 400) { super(code); this.status = status; }
}

function reply(value, status = 200, more = {}) {
  return new Response(JSON.stringify(value), { status, headers: { "Content-Type": "application/json", "Cache-Control": "no-store", ...more } });
}

function page([body, type]) {
  return new Response(body, { headers: {
    "Content-Type": `${type}; charset=utf-8`, "Cache-Control": "no-cache", "X-Content-Type-Options": "nosniff", "Referrer-Policy": "no-referrer",
    "Content-Security-Policy": "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; media-src blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    "Permissions-Policy": "camera=(self), microphone=(self)", "Strict-Transport-Security": "max-age=31536000" } });
}

async function body(request) {
  if (Number(request.headers.get("Content-Length") || Infinity) > 10_000) throw new Refused("too_large", 413);
  try {
    const found = await request.json();
    if (found && typeof found === "object" && !Array.isArray(found)) return found;
  } catch { /* answered below */ }
  throw new Refused("bad_request");
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url), path = url.pathname, address = request.headers.get("CF-Connecting-IP") || "";
    const office = env.OFFICE.get(env.OFFICE.idFromName("office"));
    try {
      if (request.method === "GET" && FILES[path]) return page(FILES[path]);
      if (request.method === "GET" && ROOM.test(path.replace(/^\/g\//, "")) && path.startsWith("/g/")) return page([guestPage, "text/html"]);
      if (path === "/studio/beat" && request.method === "POST") return reply(await office.beat(await body(request), address));
      const room = /^\/room\/([^/]+)\/(studio|guest)$/.exec(path);
      if (room && ROOM.test(room[1]) && request.headers.get("Upgrade") === "websocket") {
        const headers = new Headers({ Upgrade: "websocket", "X-Role": room[2] });
        if (room[2] === "studio") {
          const [number, key] = (request.headers.get("Authorization") || "").replace(/^Studio /, "").split(":");
          if (!(await office.approved(number || "", key || ""))) throw new Refused("not_approved", 403);
          headers.set("X-Studio", number);
        } else if (request.headers.get("Origin") !== url.origin) throw new Refused("bad_origin", 403);
        return await env.ROOM.get(env.ROOM.idFromName(room[1])).fetch("https://room/", { headers });
      }
      if (path.startsWith("/office/")) {
        const token = new RegExp(`${COOKIE}=([0-9a-f]{64})`).exec(request.headers.get("Cookie") || "")?.[1] || "";
        if (request.method === "GET" && path === "/office/state") return reply(await office.state(token));
        if (request.method !== "POST") throw new Refused("not_found", 404);
        if (request.headers.get("Origin") !== url.origin) throw new Refused("bad_origin", 403);
        const found = await office.command(path.slice(8), await body(request), token, address);
        if (found.error) throw new Refused(found.error, found.status);
        const { session, ...rest } = found;
        return reply(rest, 200, session === undefined ? {} : {
          "Set-Cookie": `${COOKIE}=${session}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=${session ? SESSION_SECONDS : 0}` });
      }
      throw new Refused("not_found", 404);
    } catch (error) {
      if (error instanceof Refused) return reply({ error: error.message }, error.status);
      console.error(error);
      return reply({ error: "failed" }, 500);
    }
  },
};

/** Knows every studio, and who may look at the list. */
export class Office extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`CREATE TABLE IF NOT EXISTS studios (number TEXT PRIMARY KEY, key TEXT NOT NULL, name TEXT NOT NULL DEFAULT '', approved INTEGER NOT NULL DEFAULT 0,
                     created INTEGER NOT NULL, seen INTEGER NOT NULL, facts TEXT NOT NULL);
                   CREATE TABLE IF NOT EXISTS owner (id INTEGER PRIMARY KEY CHECK (id = 1), salt TEXT, secret TEXT, totp TEXT, step INTEGER, code TEXT);
                   CREATE TABLE IF NOT EXISTS sessions (token TEXT PRIMARY KEY, until INTEGER NOT NULL);
                   CREATE TABLE IF NOT EXISTS tries (kind TEXT NOT NULL, address TEXT NOT NULL, time INTEGER NOT NULL);`);
  }

  one(query, ...values) { return this.sql.exec(query, ...values).toArray()[0]; }

  /** Counts a try, and refuses when there were too many. */
  limit(kind, address, most, everyone) {
    const time = now();
    this.sql.exec("DELETE FROM tries WHERE time < ?", time - 3600);
    const { mine, all } = this.one("SELECT COUNT(*) AS 'all', COALESCE(SUM(address = ?), 0) AS mine FROM tries WHERE kind = ?", address, kind);
    if (mine >= most || all >= everyone) return false;
    this.sql.exec("INSERT INTO tries VALUES (?, ?, ?)", kind, address, time);
    return true;
  }

  // ---------------------------------------------------------------- studios

  async beat(request, address) {
    const { number, key } = request;
    if (!STUDIO.test(number) || typeof key !== "string" || !/^[\w-]{40,90}$/.test(key)) return { error: "bad_request" };
    const hashed = await digest(key), time = now(), known = this.one("SELECT key, approved FROM studios WHERE number = ?", number);
    if (known && !same(known.key, hashed)) return { error: "other_studio" };
    const faults = Array.isArray(request.faults) ? request.faults.slice(0, 20)
      .filter((item) => FAULTS.includes(item?.code)).map((item) => ({ code: item.code, count: Math.min(Math.max(Number(item.count) || 1, 1), 999) })) : [];
    const facts = JSON.stringify({ version: /^\d{1,4}\.\d{1,4}\.\d{1,4}$/.test(request.version) ? String(request.version) : "", faults,
      started: Number.isInteger(request.started) && request.started > 0 && request.started < time + 86400 ? request.started : 0, on_air: request.on_air === true, trial: request.trial === true, off: request.off === true });
    if (known) this.sql.exec("UPDATE studios SET seen = ?, facts = ? WHERE number = ?", time, facts, number);
    else if (request.off !== true) {
      this.sql.exec("DELETE FROM studios WHERE approved = 0 AND seen < ?", time - FORGET_NEW);
      if (this.one("SELECT COUNT(*) AS n FROM studios WHERE approved = 0").n >= NEW_STUDIOS || !this.limit("new", address, 5, 50)) return { error: "wait", next: 3600 };
      this.sql.exec("INSERT INTO studios (number, key, created, seen, facts) VALUES (?, ?, ?, ?, ?)", number, hashed, time, time, facts);
    }
    return { approved: Boolean(known?.approved), next: BEAT_SECONDS };
  }

  async approved(number, key) {
    const known = this.one("SELECT key, approved FROM studios WHERE number = ?", number);
    return Boolean(known?.approved) && same(known.key, await digest(key));
  }

  // ---------------------------------------------------------------- the owner

  async setupCode() {
    return this.env.SETUP_CODE ? digest(this.env.SETUP_CODE) : null;
  }

  async signedIn(token) {
    const found = token && this.one("SELECT until FROM sessions WHERE token = ?", await digest(token));
    return Boolean(found && found.until > now());
  }

  /** A new setup code, which only the owner of the Cloudflare account can set, starts over. */
  async state(token) {
    const owner = this.one("SELECT salt, code FROM owner"), code = await this.setupCode();
    if (await this.signedIn(token)) return { step: "in" };
    if (!owner || (code && code !== owner.code)) return { step: code ? "setup" : "closed" };
    return { step: "sign-in", salt: owner.salt };
  }

  async command(name, request, token, address) {
    const open = name === "setup" ? this.setup : name === "sign-in" ? this.signIn : null;
    if (open) return this.limit("sign-in", address, 10, 1000) ? open.call(this, request) : { error: "wait", status: 429 };
    if (!(await this.signedIn(token))) return { error: "signed_out", status: 401 };
    const number = String(request.number || "");
    if (name === "studios") {
      return { time: now(), beat: BEAT_SECONDS, studios: this.sql.exec("SELECT number, name, approved, created, seen, facts FROM studios ORDER BY number").toArray()
        .map(({ facts, ...studio }) => ({ ...studio, ...JSON.parse(facts), approved: Boolean(studio.approved) })) };
    }
    if (name === "save") this.sql.exec("UPDATE studios SET name = ?, approved = 1 WHERE number = ?", text(request.name, 60), number);
    else if (name === "delete") this.sql.exec("DELETE FROM studios WHERE number = ?", number);
    else if (name === "sign-out") {
      this.sql.exec("DELETE FROM sessions WHERE token = ?", await digest(token));
      return { session: "" };
    } else return { error: "not_found", status: 404 };
    return {};
  }

  /** The browser sends a key that it made from the password (PBKDF2), never the password. */
  async setup(request) {
    const code = await this.setupCode(), owner = this.one("SELECT code FROM owner");
    if (!code || code === owner?.code || !same(await digest(text(request.code, 100)), code)) return { error: "bad_code", status: 403 };
    if (!/^[0-9a-f]{32}$/.test(request.salt) || !/^[0-9a-f]{64}$/.test(request.secret) || !/^[A-Z2-7]{32}$/.test(request.totp)) return { error: "bad_request", status: 400 };
    const step = await matching(request.totp, request.otp, 0);
    if (!step) return { error: "bad_otp", status: 403 };
    this.sql.exec("DELETE FROM sessions");
    this.sql.exec("INSERT OR REPLACE INTO owner VALUES (1, ?, ?, ?, ?, ?)", request.salt, await digest(request.secret), request.totp, step, code);
    return this.session();
  }

  async signIn(request) {
    const owner = this.one("SELECT * FROM owner");
    if (!owner) return { error: "bad_sign_in", status: 403 };
    const right = same(await digest(String(request.secret)), owner.secret), step = await matching(owner.totp, request.otp, owner.step);
    // Asked again, because another request may have used the same code during the waiting above.
    if (!right || !step || step <= this.one("SELECT step FROM owner").step) return { error: "bad_sign_in", status: 403 };
    this.sql.exec("UPDATE owner SET step = ?", step);
    return this.session();
  }

  async session() {
    const token = hex(crypto.getRandomValues(new Uint8Array(32))), hashed = await digest(token);
    this.sql.exec("DELETE FROM sessions WHERE until < ?", now());
    this.sql.exec("INSERT INTO sessions VALUES (?, ?)", hashed, now() + SESSION_SECONDS);
    return { session: token };
  }
}

/** The time step whose code this is (RFC 6238), or 0. A step can be used once. */
async function matching(secret, code, after) {
  if (!/^\d{6}$/.test(code)) return 0;
  const bits = [...secret].map((letter) => "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(letter).toString(2).padStart(5, "0")).join("");
  const key = await crypto.subtle.importKey("raw", Uint8Array.from(bits.match(/.{8}/g), (byte) => parseInt(byte, 2)), { name: "HMAC", hash: "SHA-1" }, false, ["sign"]);
  const current = Math.floor(now() / 30);
  for (const step of [current - 1, current, current + 1]) {
    const counter = new DataView(new ArrayBuffer(8));
    counter.setUint32(4, step);
    const mac = new DataView(await crypto.subtle.sign("HMAC", key, counter)), at = mac.getUint8(19) & 15;
    if (step > after && same(String((mac.getUint32(at) & 0x7fffffff) % 1e6).padStart(6, "0"), code)) return step;
  }
  return 0;
}

/** One guest link. It passes messages between the studio that made it and the guests who opened it. */
export class Room extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
  }

  studio() { return this.ctx.getWebSockets("studio").find((socket) => socket.readyState === WebSocket.OPEN); }

  async fetch(request) {
    const role = request.headers.get("X-Role"), [mine, theirs] = Object.values(new WebSocketPair());
    if (role === "studio") {
      const number = request.headers.get("X-Studio"), owner = await this.ctx.storage.get("studio");
      if (owner && owner !== number) return reply({ error: "not_found" }, 404);
      if (!owner) await this.ctx.storage.put("studio", number);
      await this.ctx.storage.setAlarm(Date.now() + 8 * 86400_000);
      for (const socket of this.ctx.getWebSockets("studio")) socket.close(4000, "replaced");
      this.ctx.acceptWebSocket(mine, ["studio"]);
      mine.serializeAttachment({ role });
      for (const socket of this.ctx.getWebSockets("guest")) this.send(socket, { type: "studio", there: true });
      for (const { id, name } of this.guests()) if (name) this.send(mine, { type: "knock", guest: id, name });
    } else {
      if (this.guests().length >= WAITING_GUESTS) return reply({ error: "full" }, 503);
      this.ctx.acceptWebSocket(mine, ["guest"]);
      mine.serializeAttachment({ role, id: crypto.randomUUID(), name: "", admitted: false });
      this.send(mine, { type: "studio", there: Boolean(this.studio()) });
    }
    return new Response(null, { status: 101, webSocket: theirs });
  }

  guests() { return this.ctx.getWebSockets("guest").filter((socket) => socket.readyState === WebSocket.OPEN).map((socket) => socket.deserializeAttachment()); }

  send(socket, message) {
    try { socket?.send(JSON.stringify(message)); } catch { /* it closed in this moment */ }
  }

  async webSocketMessage(socket, data) {
    let message;
    try {
      if (typeof data !== "string" || data.length > MAX_MESSAGE) throw new Error();
      message = JSON.parse(data);
      if (!message || typeof message !== "object") throw new Error();
    } catch { return socket.close(1008, "bad message"); }
    const who = socket.deserializeAttachment();
    if (who.role === "guest") return this.fromGuest(socket, who, message);
    if (message.type === "state") {
      for (const socket of this.ctx.getWebSockets("guest")) if (socket.deserializeAttachment().admitted) this.send(socket, { type: "state", on_air: message.on_air === true });
      return;
    }
    const guest = this.ctx.getWebSockets("guest").find((item) => item.deserializeAttachment().id === message.guest);
    if (!guest) return;
    if (message.type === "admit") {
      const ice = await this.ice();
      guest.serializeAttachment({ ...guest.deserializeAttachment(), admitted: true });
      this.send(guest, { type: "admit", ice });
      this.send(socket, { type: "ice", guest: message.guest, ice });
    } else if (message.type === "answer" && typeof message.sdp === "string") this.send(guest, { type: "answer", sdp: message.sdp });
    else if (message.type === "refuse") {
      this.send(guest, { type: "refuse" });
      guest.close(4001, "refused");
    }
  }

  fromGuest(socket, who, message) {
    const studio = this.studio();
    if (message.type === "knock" && !who.name) {
      const name = text(message.name, 40);
      if (!name) return;
      socket.serializeAttachment({ ...who, name });
      this.send(studio, { type: "knock", guest: who.id, name });
    } else if (message.type === "offer" && who.admitted && typeof message.sdp === "string") this.send(studio, { type: "offer", guest: who.id, sdp: message.sdp });
  }

  webSocketClose(socket, code) {
    const who = socket.deserializeAttachment();
    try { socket.close(code === 1005 || code === 1006 ? 1000 : code); } catch { /* closed already */ }
    if (who.role === "guest") { if (who.name) this.send(this.studio(), { type: "leave", guest: who.id }); }
    else if (!this.studio()) for (const guest of this.ctx.getWebSockets("guest")) this.send(guest, { type: "studio", there: false });
  }

  webSocketError(socket) { this.webSocketClose(socket, 1011); }

  /** Addresses that help two computers behind routers reach each other. The passwords last a day. */
  async ice() {
    const direct = [{ urls: ["stun:stun.cloudflare.com:3478"] }];
    if (!this.env.TURN_KEY_ID || !this.env.TURN_KEY_TOKEN) return direct;
    try {
      const response = await fetch(`https://rtc.live.cloudflare.com/v1/turn/keys/${this.env.TURN_KEY_ID}/credentials/generate-ice-servers`, {
        method: "POST", headers: { Authorization: `Bearer ${this.env.TURN_KEY_TOKEN}`, "Content-Type": "application/json" }, body: JSON.stringify({ ttl: 86400 }) });
      const found = await response.json();
      return Array.isArray(found.iceServers) ? found.iceServers : direct;
    } catch { return direct; }
  }

  async alarm() {
    if (this.studio()) return this.ctx.storage.setAlarm(Date.now() + 8 * 86400_000);
    for (const socket of this.ctx.getWebSockets()) socket.close(1000, "over");
    await this.ctx.storage.deleteAll();
  }
}

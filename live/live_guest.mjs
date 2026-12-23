import { createRequire } from "node:module";
const { chromium } = createRequire(process.env.PW || import.meta.url)("playwright-core"); const [link, mode] = process.argv.slice(2);
const b = await chromium.launch({ executablePath: "/usr/bin/google-chrome", args: ["--no-sandbox", "--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] });
try {
  const q = await (await b.newContext({ viewport: { width: 390, height: 844 }, locale: "he-IL" })).newPage(); q.setDefaultTimeout(20000); q.on("pageerror", (e) => console.log("GUEST", e.message));
  await q.addInitScript((mode) => { const Real = RTCPeerConnection; window.RTCPeerConnection = class extends Real { constructor(o) { super({ ...o, iceTransportPolicy: mode }); window.pc = this; } }; }, mode);
  await q.goto(link); await q.fill("input", "Test"); await q.click("button.main"); await q.waitForSelector("video"); await q.click("button.main");
  await q.waitForFunction(() => step === "in" || step === "over", null, { timeout: 90000 }); console.log(mode, "guest:", await q.evaluate(() => [step, problem]));
  await q.waitForTimeout(9000);
  console.log(mode, "stats:", JSON.stringify(await q.evaluate(async () => { const all = await window.pc.getStats(), out = {}; for (const r of all.values()) {
    if (r.type === "candidate-pair" && r.nominated) out.pair = [all.get(r.localCandidateId)?.candidateType, all.get(r.localCandidateId)?.relayProtocol, all.get(r.remoteCandidateId)?.candidateType, r.currentRoundTripTime];
    if (r.type === "inbound-rtp") out["in_" + r.kind] = [r.packetsReceived, r.packetsLost, r.framesDecoded, r.totalAudioEnergy]; if (r.type === "outbound-rtp") out["out_" + r.kind] = [r.frameWidth, r.framesPerSecond, Math.round(r.bytesSent / 1000)]; } return out; })));
  await q.waitForTimeout(3000); await q.locator("button.danger").click({ timeout: 5000 }).catch(() => {}); await q.waitForTimeout(500);
} catch (error) { console.log(mode, "guest error:", error.message.slice(0, 300)); }
await b.close();

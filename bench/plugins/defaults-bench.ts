// One set of plugin repositories against the 14 test titles of 2026-11-02, on a
// running release mq-bridge with a fresh data dir. Run by defaults-bench.sh.
// Usage: bun defaults-bench.ts <port> <bridgePid> <label> <repos-json> <out.jsonl>
// repos: [{ "url": "...manifest.json", "only": ["provider-id"]? }]
// Each row: rows found, whether one of the top three played through the
// loopback server (200/206 and #EXTM3U or >= 16 KiB), and for HLS the played
// playlist's length against Cinemeta's runtime, the wrong-title check.
// ONLY=<videoId,...> limits the titles.
import { appendFileSync, readFileSync } from "node:fs";

const [port, pidS, label, reposJson, outPath] = process.argv.slice(2);
const pid = Number(pidS);
const cfg: { url: string; only?: string[] }[] = JSON.parse(reposJson);
const ALL: [string, string, string][] = [
  ["tr", "tt11416594", "Karakomik Filmler: Deli"],
  ["tr", "tt13667230:1:1", "Konusanlar"],
  ["tr", "tt11093718:1:1", "Establishment: Osman"],
  ["tr", "tt27933364", "Mortal World 2"],
  ["tr", "tt6316138", "Ayla: The Daughter of War"],
  ["tr", "tt0476735", "My Father and My Son"],
  ["global", "tt32141377", "28 Years Later: The Bone Temple"],
  ["global", "tt31193180", "Sinners"],
  ["global", "tt0068646", "The Godfather"],
  ["global", "tt0903747:1:1", "Breaking Bad"],
  ["global", "tt3581920:2:1", "The Last of Us"],
  ["global", "tt22248376:1:1", "Frieren: Beyond Journey's End"],
  ["global", "tt7775622", "Free Solo"],
  ["global", "tt6751668", "Parasite"],
];
const TITLES = process.env.ONLY ? ALL.filter((t) => process.env.ONLY!.split(",").includes(t[1])) : ALL;
const caps = JSON.parse(
  readFileSync(new URL("../../apps/apple/Tests/Fixtures/engine-caps.json", import.meta.url), "utf8"),
);
delete caps._;

const ws = new WebSocket(`ws://127.0.0.1:${port}/ws`, { headers: { Origin: `http://127.0.0.1:${port}` } } as never);
const waiters = new Map<number, (b: any) => void>();
const subs = new Map<number, (snap: any) => void>();
let nextId = 1;
ws.onmessage = (e) => {
  const b = JSON.parse(String(e.data));
  if (b.id !== undefined) waiters.get(b.id)?.(b);
  else if (b.sub !== undefined && Array.isArray(b.updates)) for (const u of b.updates) subs.get(b.sub)?.(u);
};
await new Promise((r, j) => ((ws.onopen = r), (ws.onerror = j)));
const req = (op: string, f: object = {}): Promise<any> => {
  const id = nextId++;
  return new Promise((r) => {
    waiters.set(id, r);
    ws.send(JSON.stringify({ id, op, ...f }));
  });
};
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const now = () => performance.now();

function ps(): { cpu: number; rss: number } {
  const out = Bun.spawnSync(["ps", "-o", "time=,rss=", "-p", String(pid)]).stdout.toString().trim();
  const [t, rss] = out.split(/\s+/);
  const parts = t.split(":").map(Number);
  const cpu = parts.length === 3 ? parts[0] * 3600 + parts[1] * 60 + parts[2] : parts[0] * 60 + parts[1];
  return { cpu, rss: Number(rss) / 1024 };
}
function net(): number | null {
  const out = Bun.spawnSync(["nettop", "-P", "-L", "1", "-p", String(pid), "-J", "bytes_in,bytes_out", "-x"]).stdout.toString();
  const line = out.trim().split("\n").at(-1) ?? "";
  const nums = line.split(",").slice(1).map(Number).filter((n) => !Number.isNaN(n));
  return nums.length ? nums.reduce((a, b) => a + b, 0) : null;
}

// Repositories: remove what the profile has, add the config's, switch providers.
const have = await req("plugins");
for (const r of have.result?.repos ?? []) await req("removePluginRepo", { url: r.url });
let providers = 0;
for (const c of cfg) {
  const a = await req("addPluginRepo", { url: c.url });
  if (!a.ok) throw new Error(`add ${c.url}: ${JSON.stringify(a).slice(0, 300)}`);
  const repo = a.result.repos.find((r: any) => r.url === c.url) ?? a.result.repos.at(-1);
  for (const p of repo.providers) {
    const on = c.only ? c.only.includes(p.id) : p.enabled;
    if (c.only && p.enabled !== on) await req("setPluginEnabled", { url: repo.url, plugin: p.id, enabled: on });
    if (on) providers++;
  }
}
const check = await req("plugins");
const repoNames = (check.result?.repos ?? []).map((r: any) => `${r.name}:${r.providers.filter((p: any) => p.enabled).length}/${r.providers.length}`);
console.error(label, "repos", repoNames.join(" "), "providers on", providers);

const whys: string[] = [];
let lastDurMin: number | null = null;
async function hlsMinutes(url: string): Promise<number | null> {
  try {
    let text = await (await fetch(url, { signal: AbortSignal.timeout(20000) })).text();
    let base = url;
    if (text.includes("#EXT-X-STREAM-INF")) {
      const lines = text.split("\n").map((l) => l.trim());
      const i = lines.findIndex((l) => l.startsWith("#EXT-X-STREAM-INF"));
      const uri = lines.slice(i + 1).find((l) => l && !l.startsWith("#"));
      if (!uri) return null;
      base = new URL(uri, url).toString();
      text = await (await fetch(base, { signal: AbortSignal.timeout(20000) })).text();
    }
    const secs = [...text.matchAll(/#EXTINF:([\d.]+)/g)].reduce((a, m) => a + Number(m[1]), 0);
    return secs ? Math.round(secs / 6) / 10 : null;
  } catch {
    return null;
  }
}
async function playable(url: string): Promise<boolean> {
  try {
    const r = await fetch(url, { headers: { Range: "bytes=0-65535" }, signal: AbortSignal.timeout(20000) });
    whys.push(`http ${r.status} ${r.headers.get("content-type")}`);
    if (r.status !== 200 && r.status !== 206) return false;
    const reader = r.body!.getReader();
    let got = 0;
    let head = "";
    while (got < 65536) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!head) head = new TextDecoder().decode(value.slice(0, 16));
      got += value.length;
    }
    reader.cancel().catch(() => {});
    whys.push(`got ${got} head ${JSON.stringify(head.slice(0, 8))}`);
    lastDurMin = head.startsWith("#EXTM3U") ? await hlsMinutes(url) : null;
    return head.startsWith("#EXTM3U") || got >= 16384;
  } catch (err) {
    whys.push(`err ${String(err).slice(0, 80)}`);
    return false;
  }
}

const date = new Date().toISOString().slice(0, 10);
for (const [group, videoId, title] of TITLES) {
  const [imdb, s, e] = videoId.split(":");
  const kind = s ? "series" : "movie";
  const meta = (await (await fetch(`https://v3-cinemeta.strem.io/meta/${kind}/${imdb}.json`)).json()).meta ?? {};
  const eps = (meta.videos ?? []).filter((v: any) => v.season === Number(s)).length || undefined;
  const c0 = ps();
  const n0 = net();
  let peak = c0.rss;
  const sampler = setInterval(() => (peak = Math.max(peak, ps().rss)), 250);
  const t0 = now();
  let snap: any = null;
  let firstRowMs: number | null = null;
  let sawPending = false;
  let passMs: number | null = null;
  const subRes = await req("subscribe", {
    view: "versions",
    params: {
      ...caps, kind, videoId, itemId: imdb, language: "tr", network: "wifi", title: meta.name ?? title,
      releaseInfo: meta.releaseInfo, released: meta.released, runtime: meta.runtime,
      season: s ? Number(s) : undefined, episode: e ? Number(e) : undefined, episodesInSeason: s ? eps : undefined,
    },
  });
  if (!subRes.ok) throw new Error(`versions: ${JSON.stringify(subRes).slice(0, 300)}`);
  const sub = subRes.result.sub;
  const onSnap = (u: any) => {
    snap = u;
    const pr = u.plugins;
    if (!pr) return;
    if (pr.pending) sawPending = true;
    if (firstRowMs === null && pr.rows.length) firstRowMs = Math.round(now() - t0);
    if (passMs === null && !pr.pending && (sawPending || now() - t0 > 3000)) passMs = Math.round(now() - t0);
  };
  subs.set(sub, onSnap);
  onSnap(subRes.result.snapshot);
  while (passMs === null && now() - t0 < 120000) await sleep(100);
  clearInterval(sampler);
  const c1 = ps();
  const n1 = net();
  const rows = snap?.plugins?.rows ?? [];
  let tried = 0;
  let play = 0;
  let playedDur: number | null = null;
  let playedName = "";
  for (const row of rows.slice(0, 3)) {
    tried++;
    const pb = await req("subscribe", {
      view: "playback",
      params: { versionsSub: sub, key: row.key, kind, itemId: imdb, videoId, season: s ? Number(s) : undefined, episode: e ? Number(e) : undefined },
    });
    if (!pb.ok) { whys.push(`pb ${JSON.stringify(pb).slice(0, 120)}`); continue; }
    let ps1: any = pb.result.snapshot;
    subs.set(pb.result.sub, (u) => (ps1 = u));
    const w0 = now();
    while (ps1.phase === "resolving" && now() - w0 < 30000) await sleep(100);
    whys.push(`phase ${ps1.phase} manifest ${ps1.manifest} url ${ps1.url ? "yes" : "no"} empty ${ps1.empty} attempts ${JSON.stringify(ps1.attempts).slice(0, 200)}`);
    const ok = ps1.phase === "ready" && ps1.url ? await playable(ps1.url) : false;
    await req("unsubscribe", { sub: pb.result.sub });
    if (ok) {
      play = 1;
      playedDur = lastDurMin;
      playedName = `${row.sourceName ?? row.via} | ${row.releaseName}`;
      break;
    }
  }
  await req("unsubscribe", { sub });
  const sources = [...new Set(rows.slice(0, 3).map((r: any) => r.sourceName ?? r.via))];
  const row = {
    date, repo: label, manifest: cfg.map((c) => c.url + (c.only ? `#${c.only.join(",")}` : "")).join(" + "),
    title, videoId, group, providers, rows: rows.length, tried, playable: play, firstRowMs,
    passMs: passMs ?? null, gaveUp: passMs === null, cpuS: Math.round((c1.cpu - c0.cpu) * 100) / 100,
    peakRssMb: Math.round(peak), netMb: n0 !== null && n1 !== null ? Math.round(((n1 - n0) / 1048576) * 10) / 10 : null,
    topSources: sources, runtime: meta.runtime ?? null, playedMin: playedDur, playedName, whys: whys.splice(0),
  };
  appendFileSync(outPath, JSON.stringify(row) + "\n");
  console.error(label, title, `rows ${rows.length} play ${play} pass ${row.passMs}`);
}
ws.close();
process.exit(0);

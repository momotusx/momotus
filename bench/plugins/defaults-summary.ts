// The table of a defaults-bench run, one line per set, then each title that
// played with a length far from its runtime (a possible wrong title).
// Usage: bun defaults-summary.ts <rows.jsonl>
import { readFileSync } from "node:fs";

type Row = {
  repo: string; group: string; title: string; providers: number; playable: number;
  firstRowMs: number | null; passMs: number | null; cpuS: number; peakRssMb: number;
  playedMin: number | null; runtime: string | null; playedName?: string;
};
const rows: Row[] = readFileSync(process.argv[2], "utf8").trim().split("\n").map((l) => JSON.parse(l));
const sets = Map.groupBy(rows, (r) => r.repo);
const nums = (xs: (number | null)[]) => xs.filter((x): x is number => x !== null).sort((a, b) => a - b);
const at = (xs: number[], q: number) => (xs.length ? xs[Math.floor(q * (xs.length - 1))] : null);
const s = (ms: number | null) => (ms === null ? "none" : (ms / 1000).toFixed(1));

console.log("| Set | Providers | TR | Global | First row med s | Pass med s | p90 | max | <= 20 s | CPU avg / max s | RSS MB |");
console.log("|---|---|---|---|---|---|---|---|---|---|---|");
for (const [name, v] of sets) {
  const pass = nums(v.map((r) => r.passMs));
  const cpu = v.map((r) => r.cpuS);
  const played = (g: string) => `${v.filter((r) => r.group === g && r.playable).length}/${v.filter((r) => r.group === g).length}`;
  console.log(
    `| ${name} | ${v[0].providers} | ${played("tr")} | ${played("global")} | ${s(at(nums(v.map((r) => r.firstRowMs)), 0.5))} | ` +
      `${s(at(pass, 0.5))} | ${s(at(pass, 0.9))} | ${s(at(pass, 1))} | ${pass.filter((p) => p <= 20000).length} | ` +
      `${(cpu.reduce((a, b) => a + b, 0) / cpu.length).toFixed(2)} / ${Math.max(...cpu).toFixed(2)} | ${Math.max(...v.map((r) => r.peakRssMb))} |`,
  );
}
const off = rows.filter((r) => {
  const rt = Number.parseInt(r.runtime ?? "", 10);
  return r.playable && r.playedMin !== null && rt > 0 && Math.abs(r.playedMin - rt) / rt > 0.25;
});
if (off.length) {
  console.log("\nPlayed, length far from the runtime (check the title; series runtimes are rough):");
  for (const r of off) console.log(`- ${r.repo}: ${r.title}, ${r.playedMin} min vs ${r.runtime}${r.playedName ? `, ${r.playedName}` : ""}`);
}

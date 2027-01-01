import { expect, test } from "bun:test";
import { blobFor, logoSwap } from "./hosted";

test("a served file becomes a blob address with its type; a 404 becomes none", async () => {
  const url = await blobFor(async () => ({ headers: [["Content-Type", "text/vtt"]], body: new TextEncoder().encode("WEBVTT") }), "/sub/t/1/en.vtt");
  expect(url).toStartWith("blob:");
  expect((await (await fetch(url as string)).blob()).type).toStartWith("text/vtt");
  expect(await blobFor(async () => null, "/sub/t/1/en.vtt")).toBeNull();
});

test("a message's logo addresses are swapped, each made once", async () => {
  const asked: string[] = [];
  const swap = logoSwap(async (path) => (asked.push(path), path.endsWith("gone") ? null : `blob:${path.split("/").pop()}`));
  const text = JSON.stringify({ a: "http://127.0.0.1:1/logo/t/one", b: "http://127.0.0.1:1/logo/t/gone", c: "https://x.example/logo/t/one" });
  const want = JSON.stringify({ a: "blob:one", b: "http://127.0.0.1:1/logo/t/gone", c: "https://x.example/logo/t/one" });
  expect(await swap(text)).toBe(want);
  expect(await swap(text)).toBe(want);
  expect(asked).toEqual(["/logo/t/one", "/logo/t/gone"]);
});

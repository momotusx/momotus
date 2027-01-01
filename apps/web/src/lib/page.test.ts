import { afterAll, describe, expect, test } from "bun:test";
import { videoCrossOrigin } from "./page";
import { soundSupported } from "./sound";

const CHROME = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";
const mode = process.env.MODE;
const worklet = (globalThis as { AudioWorkletNode?: unknown }).AudioWorkletNode;
afterAll(() => {
  process.env.MODE = mode;
  (globalThis as { AudioWorkletNode?: unknown }).AudioWorkletNode = worklet;
});

describe("the page build plays the host's own link", () => {
  test("its <video> asks no CORS permission, the other builds do", () => {
    process.env.MODE = "production";
    expect(videoCrossOrigin()).toBe("anonymous");
    process.env.MODE = "page";
    expect(videoCrossOrigin()).toBeUndefined();
  });

  test("sound choices need that permission, so they are not offered", () => {
    (globalThis as { AudioWorkletNode?: unknown }).AudioWorkletNode = function () {};
    process.env.MODE = "production";
    expect(soundSupported(CHROME, false)).toBe(true);
    process.env.MODE = "page";
    expect(soundSupported(CHROME, false)).toBe(false);
  });
});

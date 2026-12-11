/** WebM bodies built from a fixture for the specs that need a version which fails part way. */

import { readFileSync } from "node:fs";
import { FILM_FILE } from "./source";

/** The film's (or `file`'s) first `bytes` with the frames of every cluster from `fromMs`
 * on scrambled and its structure kept: the metadata loads, the frames
 * before `fromMs` play, then the decoder fails (the element's
 * MEDIA_ERR_DECODE). Walks the clusters' Timecode and SimpleBlocks. */
export function undecodable(fromMs = 0, bytes = 1 << 20, file = FILM_FILE): Buffer {
  const b = Buffer.from(readFileSync(file).subarray(0, bytes));
  // An EBML size: its length from the leading bits, its value from the rest.
  const size = (at: number) => {
    let len = 1;
    while (len < 8 && !((b[at] ?? 0) & (0x80 >> (len - 1)))) len++;
    let value = (b[at] ?? 0) & (0xff >> len);
    for (let i = 1; i < len; i++) value = value * 256 + (b[at + i] ?? 0);
    return { len, value, unknown: value === 2 ** (7 * len) - 1 };
  };
  const idLength = (at: number) => {
    let len = 1;
    while (len < 4 && !((b[at] ?? 0) & (0x80 >> (len - 1)))) len++;
    return len;
  };
  let at = b.indexOf(Buffer.from([0x1f, 0x43, 0xb6, 0x75]));
  let blocks = 0;
  while (at >= 0 && at < b.length - 12) {
    // A cluster: its children up to its end (or the next cluster).
    const s = size(at + 4);
    const end = s.unknown ? b.length : Math.min(b.length, at + 4 + s.len + s.value);
    let child = at + 4 + s.len;
    // The cluster's Timecode (0xE7), in milliseconds at the default scale.
    let clusterMs = 0;
    while (child < end - 4) {
      if (b[child] === 0x1f && b[child + 1] === 0x43 && b[child + 2] === 0xb6 && b[child + 3] === 0x75) break;
      const id = b[child];
      const il = idLength(child);
      const cs = size(child + il);
      const data = child + il + cs.len;
      if (id === 0xe7) {
        clusterMs = 0;
        for (let i = 0; i < cs.value; i++) clusterMs = clusterMs * 256 + (b[data + i] ?? 0);
      }
      // A SimpleBlock: track number (1), timecode (2), flags (1), then the frame.
      if (id === 0xa3 && clusterMs >= fromMs) {
        for (let i = data + 4; i < Math.min(end, data + cs.value); i++) b[i] = (b[i] ?? 0) ^ 0x5a;
        blocks++;
      }
      child = data + cs.value;
    }
    at = b.indexOf(Buffer.from([0x1f, 0x43, 0xb6, 0x75]), Math.max(child, at + 4));
  }
  if (!blocks) throw new Error("no SimpleBlock found to scramble");
  return b;
}

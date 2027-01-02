import { expect, test } from "bun:test";
import { posterOf, setPosterScores } from "./posters";

const RATED = "https://api.ratingposterdb.com/key/imdb/poster-default/tt0063350.jpg?fallback=true";
const PLAIN = "https://images.metahub.space/poster/small/tt0063350/img";

test("the cover with scores shows, or the plain poster first", () => {
  expect(posterOf({ poster: RATED, posterFallback: "own" })).toEqual({ src: RATED, fallback: "own" });
  setPosterScores(false);
  expect(posterOf({ poster: RATED, posterFallback: "own" })).toEqual({ src: "own", fallback: RATED });
  // An addon that serves the cover with scores itself.
  expect(posterOf({ poster: RATED, posterFallback: null })).toEqual({ src: PLAIN, fallback: RATED });
  expect(posterOf({ poster: "own", posterFallback: null })).toEqual({ src: "own", fallback: null });
  expect(posterOf({ poster: null, posterFallback: null })).toEqual({ src: null, fallback: null });
  setPosterScores(true);
});

/** The films of "Free to watch". `file` is the Internet Archive's own copy; `status` says why the film is in the
 * public domain in the United States, as listed at `SOURCE`. Run `generate.ts` after a change, then `check.ts`. */
export const SOURCE = "https://en.wikipedia.org/wiki/List_of_films_in_the_public_domain_in_the_United_States";

export interface Film {
  id: string;
  name: string;
  item: string;
  file: string;
  status: string;
}

const noRenewal = "Copyright not renewed";

export const films: Film[] = [
  { id: "tt0063350", name: "Night of the Living Dead", item: "night_of_the_living_dead_dvd", file: "Night.mp4", status: "Released without the copyright notice the law then asked for" },
  { id: "tt0032599", name: "His Girl Friday", item: "his_girl_friday", file: "his_girl_friday.mp4", status: noRenewal },
  { id: "tt0042369", name: "D.O.A.", item: "doa_1949", file: "doa_1949.mp4", status: noRenewal },
  { id: "tt0037638", name: "Detour", item: "Detour", file: "Detour.mp4", status: noRenewal },
  { id: "tt0054033", name: "The Little Shop of Horrors", item: "Little_ShopOf_Horrors.avi", file: "The_Little_Shop_of_Horrors.mp4", status: noRenewal },
  { id: "tt0033891", name: "Meet John Doe", item: "meet_john_doe", file: "meet_john_doe.mp4", status: noRenewal },
  { id: "tt0038991", name: "The Stranger", item: "TheStranger_0", file: "The_Stranger.mp4", status: noRenewal },
  { id: "tt0046414", name: "Beat the Devil", item: "BeatTheDevil1953", file: "BeatTheDevil1954.mp4", status: noRenewal },
  { id: "tt0047542", name: "Suddenly", item: "suddenly", file: "suddenly.mp4", status: noRenewal },
  { id: "tt0034012", name: "Penny Serenade", item: "penny_serenade", file: "penny_serenade.mp4", status: noRenewal },
  { id: "tt0039152", name: "Angel and the Badman", item: "angel_and_the_badman", file: "angel_and_the_badman.mp4", status: noRenewal },
  { id: "tt0029322", name: "Nothing Sacred", item: "NothingSacred", file: "NothingSacred.mp4", status: noRenewal },
  { id: "tt0025586", name: "Of Human Bondage", item: "humanbondage", file: "HUMANBONDAGE.mp4", status: noRenewal },
  { id: "tt0039645", name: "My Favorite Brunette", item: "my_favorite_brunette", file: "my_favorite_brunette.mp4", status: noRenewal },
  { id: "tt0044789", name: "Kansas City Confidential", item: "kansascityconfidencial", file: "kansascityconfidencial.mp4", status: noRenewal },
  { id: "tt0031397", name: "Gulliver's Travels", item: "gullivers_travels1939", file: "gullivers_travels1939.mp4", status: noRenewal },
  { id: "tt0029606", name: "A Star Is Born", item: "AStarIsBorn", file: "AStarIsBorn.mp4", status: noRenewal },
  { id: "tt0038988", name: "The Strange Love of Martha Ivers", item: "Martha_Ivers", file: "Martha_Ivers.mp4", status: noRenewal },
  { id: "tt0031593", name: "Love Affair", item: "LoveAffair", file: "LoveAffair.mp4", status: noRenewal },
  { id: "tt0041098", name: "Africa Screams", item: "AfricaScreams", file: "Africa_Screams.mp4", status: noRenewal },
];

export const fileUrl = (f: Film) => `https://archive.org/download/${f.item}/${encodeURIComponent(f.file)}`;

/** The page build's Apps page (`/apps`): what exists, and what to do after installing. */
import { For } from "solid-js";
import { autoFocusSoon } from "../focus/dom";

const RELEASES = "https://github.com/momotusx/momotus/releases/latest";

const APPS = [
  ["Android phone and tablet", "Download momotus-android-arm64-phone.apk, open it on the device and allow installs from that source."],
  ["Android TV and Fire TV", "On a 64-bit TV take momotus-android-arm64-phone.apk, on a 32-bit device such as a Fire TV stick momotus-android-armv7-firetv.apk. Open it on the TV and allow installs from that source."],
  ["Windows", "Download the file ending in windows-x64 setup.exe and run it."],
  ["LG TV (webOS)", "It has not been tried on a real TV. Turn on Developer Mode with LG's Developer Mode app (it needs an LG developer account), then install the file ending in .ipk with webOS Dev Manager. Developer Mode lapses after 1000 hours unless renewed, and the TV then removes the app."],
] as const;

export default function Apps() {
  return (
    <main class="stub" data-vscroll>
      <h1>Apps</h1>
      <p>Momotus runs on Android, Android TV, Fire TV, Windows and LG. There is no app for iPhone, iPad, Mac or Linux yet.</p>
      <section class="acts" data-reveal-top>
        <a class="btn primary" href={RELEASES} target="_blank" rel="noreferrer" data-f="apps:releases" data-autofocus ref={(el) => autoFocusSoon(() => el)}>
          Releases on GitHub
        </a>
      </section>
      <For each={APPS}>
        {([name, how], i) => (
          <section tabindex="-1" data-f={`apps:${i()}`}>
            <h2>{name}</h2>
            <p class="note">{how}</p>
          </section>
        )}
      </For>
      <section tabindex="-1" data-f="apps:after">
        <h2>After installing</h2>
        <p class="note">Open Momotus and finish the first run. Add your own sources in Settings, then search for the title again.</p>
      </section>
    </main>
  );
}

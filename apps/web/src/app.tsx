import { A, MemoryRouter, type RouteSectionProps, Route, Router, useLocation, useNavigate } from "@solidjs/router";
import CalendarDays from "lucide-solid/icons/calendar-days";
import ChevronLeft from "lucide-solid/icons/chevron-left";
import CircleAlert from "lucide-solid/icons/circle-alert";
import Compass from "lucide-solid/icons/compass";
import House from "lucide-solid/icons/house";
import LibraryBig from "lucide-solid/icons/library-big";
import RefreshCw from "lucide-solid/icons/refresh-cw";
import X from "lucide-solid/icons/x";
import SearchIcon from "lucide-solid/icons/search";
import Settings from "lucide-solid/icons/settings";
import { type Component, createEffect, createMemo, createRenderEffect, createSignal, For, on, onCleanup, Show, untrack } from "solid-js";
import { ProfileMenu } from "./components/avatar";
import Brand from "./components/brand";
import { DownloadStatus, OfflineBanner } from "./components/download";
import { KidsMenuHost } from "./components/kids";
import { bridge, elsewhere, keepsNothing, setKeepsNothing, link, listEveryKind, lostWords, takenOff } from "./core/client";
// Error reports: the core hears who this app is and its uncaught errors (plans/error-reports.md 6.5).
import "./core/reports";
// The debrid accounts follow the core from the start, whatever screen is open.
import "./core/debrid";
import "./core/trakt";
// A sign-out with removal that a reload cut short goes on (D13).
import "./core/wipe";
import { gateOpen, incognito, intro, profiles, profilesFailed, resetProfileState } from "./core/profiles";
import { EndedNotice, IncognitoIntro, IncognitoWarning } from "./components/incognito";
import { setTitle } from "./incognito";
import { autoFocusSoon, focusRail, focusTop, installFocus, readPathFrom, move, railHasFocus, restoreSoon, sliding, viewerMoving } from "./focus/dom";
import { screenChanged } from "./focus/ghost-tap";
import { type Form, form } from "./form";
import { parentOf } from "./lib/parent";
import { couldNotStart, platformBack, startFailed } from "./lib/webos";
import { kidsBlocked, kidsSession, takenOffHere } from "./lib/kids";
import { kidsLine } from "./lib/words";
import { isSettingsPage } from "./lib/settings-sections";
import { backThenReplace, currentPathname, endMemory, entryOwner, historyBase, historyDepth, leaveGuarded, markBack, resetHistoryBase, stampEntriesWith, startMemory, takeAfterBack, takeBack } from "./history";
import Addons from "./screens/addons";
import Apps from "./screens/apps";
import { coreInPage } from "./lib/page";
import FindAddons from "./screens/find-addons";
import Plugins from "./screens/plugins";
import CalendarScreen from "./screens/calendar";
import Debrid from "./screens/debrid";
import Discover from "./screens/discover";
import Home, { setHomeHere } from "./screens/home";
import HomeRows from "./screens/home-rows";
import StreamChoice from "./screens/stream-choice";
import Import from "./screens/import";
import Downloads, { DOWNLOADS, DownloadedSeries } from "./screens/downloads";
import Library from "./screens/library";
import Onboarding, { RecommendedAddons } from "./screens/onboarding";
import Pairing from "./screens/pairing";
import ProfilesScreen, { EditProfile, ManageProfiles, Picker } from "./screens/profiles";
import Player from "./screens/player";
import Zap from "./screens/zap";
import { ZapButton } from "./components/zap-button";
import Search, { leaveSearch, openSearch, SearchOverlay, searchOpen } from "./screens/search";
import SettingsScreen from "./screens/settings";
import SignInScreen, { EmailSignIn, Found, NewAccount, OtherWays, OwnServer } from "./screens/sign-in";
import SyncScreen, { AddDevice, ForkReview, MakeKit, RecoverAccount, ReportLost, StartAccount } from "./screens/sync";
import { Stub } from "./screens/stub";
import TraktScreen from "./screens/trakt";
import Title from "./screens/title";
import Versions from "./screens/versions";
import { wallShown } from "./components/wall";

type Destination = { path: string; label: string; icon: Component<{ "aria-hidden"?: boolean }>; tool?: boolean };
const destinations: Destination[] = [
  { path: "/", label: "Home", icon: House },
  { path: "/discover", label: "Discover", icon: Compass },
  { path: "/library", label: "Library", icon: LibraryBig },
  { path: "/calendar", label: "Calendar", icon: CalendarDays },
  { path: "/search", label: "Search", icon: SearchIcon, tool: true },
  { path: "/settings", label: "Settings", icon: Settings, tool: true },
];
// Downloads live under Library and keep it lit (plans/offline-downloads.md 3.4).
const section = (path: string) => (isSettingsPage(path) ? "/settings" : path.startsWith("/library/") ? "/library" : path);
const hasNav = (path: string) => destinations.some((d) => d.path === section(path));
// Settings is a place without a bar item: the profile's menu at the bar's far right opens it (plans/nav-profile.md).
const barPlaces = destinations.filter((d) => d.path !== "/settings");
// The phone has five tabs, the profile last: Calendar is a row at the top of Library, lit as Library (design/DECISION.md, Navigation).
const phoneTabs = barPlaces.filter((d) => d.path !== "/calendar");
const lit = (path: string) => (form() === "phone" && path === "/calendar" ? "/library" : section(path));
/** A kids session's bar has no Discover or Calendar (plans/m11-kids.md section 5). */
const forKids = (places: Destination[]) => (kidsSession(profiles()) ? places.filter((d) => !kidsBlocked(d.path)) : places);

/** Where a pushed page draws its back link (phone and desktop; TV has the remote's Back): over the title's art, or as a
 * bar of its own above Versions and the profile switcher (design/DECISION.md, Navigation). */
function backAt(path: string, form: Form): "art" | "bar" | null {
  const parts = path.split("/").filter(Boolean);
  // A Settings section is its own page on the phone, a pane beside the menu elsewhere.
  if (parts[0] === "settings" && parts[1]) return form === "phone" ? "bar" : null;
  if (parts[0] === "title" && parts.length === 3) return "art";
  if (parts[0] === "title" && parts[3] === "versions") return "bar";
  return path === "/profiles" || path === "/apps" ? "bar" : null;
}

/** How long the focus rests on a TV tab before its place shows: the androidx.tv TabRow's debounce. Longer than a
 * held arrow's repeat, so a sweep across the bar opens no place on the way. */
const TAB_SETTLE_MS = 250;

/** Search opens as a palette over the screen you are on; its route stays for
 * deep links (and is where the palette lives when you are already there). */
const paletteClick = (path: string) => (e: MouseEvent) => {
  if (path !== "/search" || currentPathname() === "/search") return;
  e.preventDefault();
  openSearch();
};

/** TV and desktop (design/DECISION.md, Navigation), the wordmark at the left. TV: a solid tab
 * bar centered at the top, every tab with its word (Search and Settings with their icon too),
 * the profile at its end. Desktop: tv.apple.com's black header, text tabs in the middle, Search
 * and the profile at the right. */
function TopNav() {
  const location = useLocation();
  const navigate = useNavigate();
  const tv = () => form() === "tv";
  // TV: a tab the viewer moves onto (an arrow) and keeps the focus on for TAB_SETTLE_MS shows its place, as Apple TV's
  // tab bar does; the focus stays on it. A focus put back on a tab (the Search palette closing) shows nothing. A replace, as a tab bar switches: Back from any place still goes Home (parentOf).
  let settle: ReturnType<typeof setTimeout> | undefined;
  const rest = (path: string) => {
    clearTimeout(settle);
    if (!tv() || leaveGuarded() || section(location.pathname) === path) return;
    settle = setTimeout(() => navigate(path, { replace: true }), TAB_SETTLE_MS);
  };
  onCleanup(() => clearTimeout(settle));
  // TV, a remote's Select (a click with no pointer, `detail` 0): on the place shown it goes into it, as on Apple TV;
  // on another place it shows that one at once, the same replace as the settle, which it ends. A pointer's click
  // stays the link it was.
  const select = (path: string) => (e: MouseEvent) => {
    clearTimeout(settle);
    // Search opens its palette, unless its page is the place shown: then OK goes into it as on any tab (W10).
    const shown = section(location.pathname) === path;
    if (!tv() || e.detail !== 0 || (path === "/search" && !shown)) return paletteClick(path)(e);
    e.preventDefault();
    if (shown) move("down");
    else navigate(path, { replace: true });
  };
  const link = (d: Destination) => (
    <A
      href={d.path}
      end
      class="nav"
      classList={{ on: section(location.pathname) === d.path }}
      data-f={`nav:${d.path}`}
      on:click={select(d.path)}
      on:focus={() => viewerMoving() && rest(d.path)}
      on:blur={() => clearTimeout(settle)}
    >
      <Show when={d.tool && tv()}>
        <d.icon aria-hidden />
      </Show>
      <span>{d.label}</span>
    </A>
  );
  // The profile menu's Settings: Settings' first page (from one of its pages too). On TV a replace, as a tab switches,
  // and on the first page itself it goes into the page, as Select on the shown tab did.
  const settings = () => {
    clearTimeout(settle);
    if (!tv()) navigate("/settings");
    else if (location.pathname === "/settings") move("down");
    else navigate("/settings", { replace: true });
  };
  const profile = () => <ProfileMenu lit={section(location.pathname) === "/settings"} onSettings={settings} />;
  // Desktop: Search sits at the right in the header field's place; it opens the palette.
  const search = destinations.find((d) => d.path === "/search") as Destination;
  return (
    <nav class="topnav" aria-label="Main" data-fgroup="rail" inert={searchOpen() || undefined}>
      <span class="brand">
        <Brand alone />
      </span>
      <div class="tabbar">
        <For each={forKids(tv() ? barPlaces : barPlaces.filter((d) => d !== search))}>{link}</For>
        <Show when={tv()}>
          {/* An action at the bar's end, out of the tabs and their settle (plans/zap.md 2.1). */}
          <ZapButton class="nav" word />
          {profile()}
        </Show>
      </div>
      <Show when={!tv()}>
        <div class="topnav-end">
          <ZapButton class="nav zap-btn" />
          <A href={search.path} end class="nav nav-field" classList={{ on: section(location.pathname) === search.path }} data-f="nav:/search" on:click={paletteClick(search.path)}>
            <search.icon aria-hidden />
            <span>{search.label}</span>
          </A>
          {profile()}
        </div>
      </Show>
    </nav>
  );
}

/** The phone: the iPhone's floating glass capsule, four places and the profile, the selected one in the key blue. */
function Tabs() {
  const location = useLocation();
  const navigate = useNavigate();
  return (
    <nav class="tabs" aria-label="Main" inert={searchOpen() || undefined}>
      <For each={forKids(phoneTabs)}>
        {(d) => (
          <A href={d.path} end classList={{ on: lit(location.pathname) === d.path }} on:click={paletteClick(d.path)}>
            <d.icon aria-hidden />
            <span>{d.label}</span>
          </A>
        )}
      </For>
      <ProfileMenu tab lit={lit(location.pathname) === "/settings"} onSettings={() => navigate("/settings")} />
    </nav>
  );
}

/** The one way on from a lost core or a profile list that did not come: nothing else on screen can act, so a remote
 * needs the focus here from the start. */
function Reload() {
  return (
    <button class="btn" data-f="banner:reload" ref={(el) => autoFocusSoon(() => el)} onClick={() => location.reload()}>
      <RefreshCw aria-hidden />
      Reload
    </button>
  );
}

let focusInstalled = false;
// The shell's Back: a router swap (Incognito) mounts a new shell, whose Back the keys then reach.
let shellBack = () => {};

// TV and desktop keep Home while a title, its Versions or the player is over it (`keepHome`): Back from a title
// rebuilt every shelf, tile and the hero, the slowest press of the app (about 1.2 s at 4x CPU on Chromium 79, 0.1 s on
// a current one). The phone's page scrolls the document, so its Home stays a route of its own.
const keepHome = () => form() !== "phone";
const HomeRoute = () => (
  <Show when={!keepHome()}>
    <Home />
  </Show>
);

function Shell(props: RouteSectionProps) {
  const location = useLocation();
  const [homeShown, setHomeShown] = createSignal(false);
  createRenderEffect(() => {
    const here = location.pathname === "/";
    setHomeHere(here);
    // Kept only under what opens from it (a title, its Versions, the player): any other place closes Home's views, as a
    // profile switch needs (the core refuses one while a view is open).
    if (here) setHomeShown(true);
    else if (!/^\/(title|play)\//.test(location.pathname)) setHomeShown(false);
  });
  // Off a video's Versions page and its player, every kind is listed again (plans/plugins-and-marketplace.md 4.2).
  createEffect(on(() => location.pathname, (path) => !/\/versions\/|^\/play\//.test(path) && listEveryKind()));
  // A new page under the finger: the second tap of a double tap presses nothing on it (focus/ghost-tap.ts).
  createEffect(on(() => location.pathname, () => screenChanged(), { defer: true }));
  const navigate = useNavigate();
  const back = () => {
    // TV, on Home and a place (plans/tv-dpad.md W3): Back on a page scrolled down goes to its top and first focus
    // (Home's Play), then to its tab, as Menu does on Apple TV; Back on the bar goes on (Home: the platform's exit).
    const place = destinations.some((d) => d.path === location.pathname);
    if (form() === "tv" && place && (focusTop() || focusRail())) return;
    // TV: Back on the bar of a place other than Home goes Home, past whatever was pushed under it (a Settings page),
    // as the Android stack does: back to the app's first entry, which becomes Home.
    if (form() === "tv" && location.pathname !== "/" && railHasFocus()) {
      const up = historyDepth() - historyBase();
      if (up > 0) return backThenReplace("/", up);
      markBack();
      navigate("/", { replace: true });
      return;
    }
    if (historyDepth() > historyBase()) {
      markBack();
      history.back();
      return;
    }
    const parent = parentOf(location.pathname, form(), location.search);
    if (!parent) return platformBack(); // Home is the root: the platform shell owns exit (a no-op off webOS).
    markBack();
    navigate(parent, { replace: true });
  };
  shellBack = back;
  if (!focusInstalled) {
    focusInstalled = true;
    installFocus(() => shellBack());
    readPathFrom(currentPathname);
  }
  // A route belongs to the profile its history entry was opened under
  // (`entryOwner`, written with the entry itself). An entry of another profile
  // never renders: after a switch or a reload when another tab switched, Home
  // opens as a new entry above the old ones; reached through the browser's own
  // Back or Forward, Home replaces it. Either way the app's Back stops there.
  // The session's profile, locked or not: an entry opened behind the locked
  // picker belongs to the profile that was locked, so unlocking it opens the
  // asked page and choosing another opens Home. Entries of another profile
  // reached with the browser's Back or Forward become Home in history.ts.
  const session = () => profiles()?.active;
  stampEntriesWith(session, gateOpen);
  const foreign = createMemo(() => {
    const active = session();
    const owner = entryOwner();
    return gateOpen() && !!active && !!owner && owner !== active;
  });
  // The session changed (a switch, another profile after the locked picker,
  // a reload after another tab switched): Home opens as a new entry above the
  // old profile's ones. No navigation is under way here, so history is settled.
  createEffect(
    on([session, gateOpen], ([active, isOpen]) => {
      if (!active) return;
      const owner = untrack(entryOwner);
      // A fresh tab's first entry, or one written before the core said who runs.
      if (!owner) return void history.replaceState(history.state, "");
      if (!isOpen || owner === active) return;
      if (currentPathname() === "/") {
        resetHistoryBase();
        history.replaceState(history.state, "");
      } else {
        resetHistoryBase(historyDepth() + 1);
        navigate("/");
      }
    }),
  );
  // A page scrolled away from its top slides under the floating pill: the
  // scrim behind the pill shows then. Scroll does not bubble, so listen in
  // the capture phase; a new page starts at its top until it scrolls.
  const [scrolled, setScrolled] = createSignal(false);
  // The phone's page scrolls the document itself, which no element above sees. Only Back's row reads it: the
  // scrim behind the pill stays off there, as a live layer over every frame of a fling (home-perf).
  const [docScrolled, setDocScrolled] = createSignal(false);
  const watchScroll = (app: HTMLDivElement) => {
    app.addEventListener(
      "scroll",
      (e) => {
        const page = e.target;
        // webOS: a slide (focus/dom.ts) has the page scrolled before its rows arrive; the scroll its end sends counts.
        if (sliding()) return;
        if (page instanceof HTMLElement && page.hasAttribute("data-vscroll")) setScrolled(page.scrollTop > 0);
      },
      { capture: true, passive: true },
    );
    const onWindow = () => setDocScrolled(window.scrollY > 0);
    window.addEventListener("scroll", onWindow, { passive: true });
    onCleanup(() => window.removeEventListener("scroll", onWindow));
  };
  createEffect(
    on(
      () => location.pathname,
      () => {
        const then = takeAfterBack();
        if (then && then !== location.pathname) return navigate(then, { replace: true });
        // A new page starts at its top, but a phone's document may keep its scroll with no event to follow. A kept Home
        // comes back where it was, with no scroll to say so.
        const kept = location.pathname === "/" && keepHome() ? document.querySelector<HTMLElement>(".home > main[data-vscroll]") : null;
        setScrolled(!!kept && kept.scrollTop > 0);
        setDocScrolled(window.scrollY > 0);
        // The tab and history name the screen; a title, Versions and the
        // player name their title themselves once it is known.
        const path = location.pathname;
        // Full screen is for the play: the next episode or version keeps it,
        // any other screen ends it.
        if (!path.startsWith("/play/") && document.fullscreenElement) void document.exitFullscreen().catch(() => undefined);
        if (!path.startsWith("/title/") && !path.startsWith("/play/")) {
          // Downloads sits under Library but names itself (plans/offline-downloads.md 3.4).
          const named = path.startsWith(DOWNLOADS) ? "Downloads" : destinations.find((d) => d.path === section(path))?.label;
          setTitle(named ? `${named} · Momotus` : "Momotus");
        }
        // A new screen (a result was opened, or Back) leaves the palette.
        leaveSearch(location.pathname + location.search);
        const wasBack = takeBack();
        // Touch has no cursor to place; remotes and keyboards do.
        if (form() !== "phone") restoreSoon(wasBack);
      },
    ),
  );
  // A page a kids session never opens, typed or linked, goes Home in its place: the core refuses its views anyway.
  const barred = () => kidsSession(profiles()) && kidsBlocked(location.pathname);
  createEffect(on(barred, (b) => b && navigate("/", { replace: true })));
  // A title that left the kids list while its page or player was open (plans/m11-kids.md 8): the core closed its
  // views, the screen goes Home and says why there, until the next screen.
  const [takenOffSaid, setTakenOffSaid] = createSignal(false);
  createEffect(
    on(takenOff, (t) => {
      if (!t || !takenOffHere(location.pathname, t.items)) return;
      navigate("/", { replace: true });
      setTakenOffSaid(true);
    }, { defer: true }),
  );
  createEffect(on(() => location.pathname, (path) => path !== "/" && setTakenOffSaid(false), { defer: true }));
  // The session's kids profile was made standard: the core closed its views and the session goes on unlocked as a
  // standard profile, so every screen opens again from Home, as after a switch.
  const [access, setAccess] = createSignal(0);
  onCleanup(
    bridge.onAccess(() => {
      void resetProfileState().then(() => {
        setAccess((n) => n + 1);
        navigate("/", { replace: true });
      });
    }),
  );
  // First run's sheets (the import and the recovery kit among them) sit over the wall: no bar over them.
  const nav = () => hasNav(location.pathname) && !wallShown();
  const backPlace = () => (form() === "tv" ? null : backAt(location.pathname, form()));
  // Nothing of a profile shows before the core says which one runs and
  // whether it is locked (plans/m11-profiles.md, P1 apps v2 5).
  return (
    <div class="app" ref={watchScroll}>
      {/* A lost core takes the profile with it: nothing shows until a reload starts the next one. */}
      <Show when={!elsewhere()} fallback={<main class="stub"><h1>Momotus</h1><p role="status">Momotus is open in another tab.</p></main>}>
      <Show when={link() !== "closed"}>
        <Show
          when={profiles()}
          fallback={
            <Show when={profilesFailed()} fallback={
                <div class="boot brand" role="status" aria-label="Momotus is starting">
                  <Brand fill />
                </div>
              }>
              {(r) => (
                <p class="banner bad" role="status">
                  {r()}
                  <Reload />
                </p>
              )}
            </Show>
          }
        >
          <Show when={gateOpen()} fallback={<Picker mode={profiles()?.locked ? "locked" : "start"} />}>
            <Show when={!foreign()}>
            {/* Incognito's intro, on every entry, until Continue. */}
            <Show when={!intro()} fallback={<IncognitoIntro />}>
            {/* Offline, on every page but TV's and the player's (plans/offline-downloads.md 3.5). */}
            <OfflineBanner />
            <Show when={nav() && form() !== "phone"}>
              <div class="nav-scrim" classList={{ on: scrolled() }} aria-hidden="true" />
              <TopNav />
            </Show>
            <Show when={backPlace()}>
              {(place) => (
                <div class="backbar" classList={{ bar: place() === "bar", under: scrolled() || docScrolled() }} inert={searchOpen() || undefined}>
                  <a
                    class="back"
                    href={incognito() ? "/" : (parentOf(location.pathname, form(), location.search) ?? "/")}
                    data-f="back"
                    on:click={(e) => {
                      e.preventDefault();
                      back();
                    }}
                  >
                    <ChevronLeft aria-hidden />
                    <span class="back-word">Back</span>
                  </a>
                </div>
              )}
            </Show>
            <div class="screen" classList={{ barred: backPlace() === "bar" }} inert={searchOpen() || undefined}>
              <Show when={access() + 1} keyed>
                <Show when={keepHome() && homeShown()}>
                  <Home />
                </Show>
                <Show when={!barred()}>{props.children}</Show>
              </Show>
            </div>
            <Show when={takenOffSaid() && location.pathname === "/"}>
              <p class="banner kids-taken" role="status">
                {kidsLine("takenOff")}
                <button class="banner-x" data-f="banner:taken-off" aria-label="Dismiss" onClick={() => setTakenOffSaid(false)}>
                  <X aria-hidden />
                </button>
              </p>
            </Show>
            <Show when={nav() && form() === "phone"}>
              <Tabs />
            </Show>
            <Show when={searchOpen()}>
              <SearchOverlay />
            </Show>
            {/* A refused download op says so here, whatever page sent it. */}
            <DownloadStatus />
            <KidsMenuHost />
            <IncognitoWarning />
            <EndedNotice />
            </Show>
            </Show>
          </Show>
        </Show>
      </Show>
      </Show>
      <Show when={keepsNothing() && link() !== "closed"}>
        <p class="banner" role="status">
          This window keeps nothing. Your library is gone when you close it.
          <button class="banner-x" data-f="banner:keeps-nothing" aria-label="Dismiss" onClick={() => setKeepsNothing(false)}>
            <X aria-hidden />
          </button>
        </p>
      </Show>
      <Show when={link() === "closed"}>
        {/* A TV whose service could not be started again: a reload cannot help, reopening the app can. */}
        <Show
          when={startFailed()}
          fallback={
            <p class="banner bad" role="status">
              <CircleAlert aria-hidden />
              {lostWords}
              <Reload />
            </p>
          }
        >
          <p class="banner bad" role="alert">
            <CircleAlert aria-hidden />
            {couldNotStart}
          </p>
        </Show>
      </Show>
    </div>
  );
}

const NotFound = () => <Stub title="Not found" text="This page does not exist in Momotus." />;

/** Incognito runs the router from memory (plans/batch-10-incognito.md 5.5): the address stays "/", links say "/" and
 * carry their route in `data-route`, and the browser's entries hold only a step. The bridge client lives outside the
 * shell, so the session goes on through the swap. */
export function App() {
  return (
    <Show when={incognito()} keyed fallback={<Router root={Shell}>{routes()}</Router>}>
      {(_on) => {
        onCleanup(endMemory);
        return (
          <MemoryRouter root={Shell} explicitLinks history={startMemory() as never}>
            {routes()}
          </MemoryRouter>
        );
      }}
    </Show>
  );
}

function routes() {
  return (
    <>
      <Route path="/" component={HomeRoute} />
      <Route path="/title/:kind/:id" component={Title} />
      <Route path="/title/:kind/:id/versions/:videoId" component={Versions} />
      <Route path="/play/:kind/:id/:videoId" component={Player} />
      <Route path="/zap" component={Zap} />
      <Route path="/welcome" component={Onboarding} />
      <Route path="/sign-in" component={SignInScreen} />
      <Route path="/sign-in/other" component={OtherWays} />
      <Route path="/sign-in/server" component={OwnServer} />
      <Route path="/sign-in/email" component={EmailSignIn} />
      <Route path="/sign-in/new" component={NewAccount} />
      <Route path="/sign-in/found" component={Found} />
      <Route path="/settings/:section?" component={SettingsScreen} />
      <Route path="/search" component={Search} />
      <Route path="/discover" component={Discover} />
      <Route path="/library" component={Library} />
      <Route path="/library/downloads" component={Downloads} />
      <Route path="/library/downloads/:itemId" component={DownloadedSeries} />
      <Route path="/calendar" component={CalendarScreen} />
      <Route path="/addons" component={Addons} />
      <Route path="/apps" component={coreInPage() ? Apps : NotFound} />
      <Route path="/recommended-addons" component={RecommendedAddons} />
      <Route path="/find-addons" component={FindAddons} />
      <Route path="/plugins" component={Plugins} />
      <Route path="/import" component={Import} />
      <Route path="/pair" component={Pairing} />
      <Route path="/sync" component={SyncScreen} />
      <Route path="/sync/start" component={StartAccount} />
      <Route path="/sync/recover" component={RecoverAccount} />
      {/* The web approves no device (plans/accounts.md 4.2): "Use your phone to sign in other
          devices". The approve page stays in development builds, for the e2e peers. */}
      <Route path="/sync/add" component={import.meta.env.DEV ? AddDevice : NotFound} />
      <Route path="/sync/kit" component={MakeKit} />
      <Route path="/sync/lost/:id" component={ReportLost} />
      <Route path="/sync/fork" component={ForkReview} />
      <Route path="/home-rows" component={HomeRows} />
      <Route path="/stream-choice" component={StreamChoice} />
      <Route path="/debrid" component={Debrid} />
      <Route path="/trakt" component={TraktScreen} />
      <Route path="/profiles" component={ProfilesScreen} />
      <Route path="/profiles/manage" component={ManageProfiles} />
      <Route path="/profiles/new" component={EditProfile} />
      <Route path="/profiles/edit/:id" component={EditProfile} />
      <Route path="*" component={NotFound} />
    </>
  );
}

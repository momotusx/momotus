import Download from "lucide-solid/icons/download";
import { appButton, appDevice, type AppReason, linksApp } from "../lib/app-offer";
import { RouteA } from "./route-link";

/** The way to the Apps page beside the line: the device's button, or a plain one where there is no app. */
export function AppLink(props: { at: string; why: AppReason; big?: boolean }) {
  const button = appButton(appDevice());
  if (!linksApp(appDevice(), props.why)) return null;
  return (
    <RouteA class={`btn${button ? " primary" : ""}${props.big ? " big" : ""}`} href="/apps" data-f={props.at} data-autofocus>
      <Download aria-hidden />
      {button ?? "See the apps"}
    </RouteA>
  );
}

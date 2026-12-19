import { useSyncExternalStore } from "react";
import { DownloadSimple, GithubLogo } from "@phosphor-icons/react";
import {
  COMING_SOON,
  DOWNLOAD_BUTTONS,
  HERO,
  LINKS,
  PRIMARY_DOWNLOAD,
  RELEASED,
  type DownloadOs,
} from "../../content";
import { CommandBox } from "../ui";

/* The visitor's system, read once on the client. The server render and the first
   client render say macOS (the default), then React swaps in the real value. A
   missing or odd user agent keeps macOS; phones and tablets keep it too, because
   the desktop build is what they would download for later. */

type UaData = { platform?: string };

function detect(): DownloadOs {
  if (typeof navigator === "undefined") return "macOS";
  const data = (navigator as Navigator & { userAgentData?: UaData }).userAgentData;
  const hint = `${data?.platform ?? ""} ${navigator.platform ?? ""} ${navigator.userAgent ?? ""}`;
  if (/android|iphone|ipad|ipod/i.test(hint)) return "macOS";
  if (/win/i.test(hint) && !/darwin/i.test(hint)) return "Windows";
  if (/mac/i.test(hint)) return "macOS";
  if (/linux|x11|cros/i.test(hint)) return "Linux";
  return "macOS";
}

const noop = () => () => {};

function useOs(): DownloadOs {
  return useSyncExternalStore(noop, detect, () => "macOS");
}

/**
 * The hero's two actions: the install command with Copy, and the app download for the
 * visitor's system. Not released: the docs and GitHub, nothing that would 404.
 */
export function HeroActions() {
  const os = useOs();
  if (!RELEASED) {
    return (
      <div className="cta">
        <a className="btn btn-amber" href={LINKS.docs}>
          {COMING_SOON.cta}
        </a>
        <a className="btn btn-ghost" href={LINKS.github}>
          <GithubLogo className="ico" aria-hidden="true" />
          View on GitHub
        </a>
      </div>
    );
  }
  return (
    <div className="cta">
      <CommandBox command={HERO.command} copyLabel="Copy the install command" />
      <a className="btn btn-ghost" href={PRIMARY_DOWNLOAD[os].url}>
        <DownloadSimple className="ico" aria-hidden="true" />
        {HERO.download}
      </a>
    </div>
  );
}

/** One download per system; the visitor's own is the filled button. */
export function DownloadButtons() {
  const os = useOs();
  return (
    <div className="dl">
      {DOWNLOAD_BUTTONS.map((d) => (
        <a
          key={d.os}
          className={d.os === os ? "btn btn-amber" : "btn btn-ghost"}
          href={d.url}
          aria-label={`Download Yardmaster for ${d.os} (${d.label})`}
        >
          <DownloadSimple className="ico" aria-hidden="true" />
          {d.os}
        </a>
      ))}
    </div>
  );
}

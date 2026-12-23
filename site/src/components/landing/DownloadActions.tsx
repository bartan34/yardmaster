import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { DownloadSimple, GithubLogo, X } from "@phosphor-icons/react";
import {
  COMING_SOON,
  DOWNLOAD_BUTTONS,
  FIRST_LAUNCH,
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

/** What to do with the DMG, shown the moment it starts downloading: without the command
 * macOS does not open the app, and few people go looking for it in the docs. */
function FirstLaunchDialog({ onClose }: { onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    if (dialog && !dialog.open) dialog.showModal();
  }, []);
  const [move, run, find] = FIRST_LAUNCH.steps;
  return (
    <dialog
      ref={ref}
      className="first"
      aria-labelledby="first-title"
      onClose={onClose}
      onClick={(e) => {
        // The dialog's own box is padded by its child, so this is the backdrop.
        if (e.target === e.currentTarget) e.currentTarget.close();
      }}
    >
      <div className="first-in">
        <button type="button" className="first-x" aria-label={FIRST_LAUNCH.close} onClick={() => ref.current?.close()}>
          <X className="ico" aria-hidden="true" />
        </button>
        <h2 id="first-title">{FIRST_LAUNCH.title}</h2>
        <p className="sub">{FIRST_LAUNCH.lede}</p>
        <ol>
          <li>{move}</li>
          <li>
            {run}
            <CommandBox command={FIRST_LAUNCH.command} copyLabel="Copy the first launch command" />
          </li>
          <li>{find}</li>
        </ol>
        <p className="fine">
          {FIRST_LAUNCH.note} <a href={LINKS.firstLaunch}>{FIRST_LAUNCH.noteLink}</a>.
        </p>
      </div>
    </dialog>
  );
}

/** A download link; the macOS one also opens the first launch steps. */
function DownloadLink({
  os,
  url,
  className,
  label,
  children,
}: {
  os: DownloadOs;
  url: string;
  className: string;
  label?: string;
  children: ReactNode;
}) {
  const [steps, setSteps] = useState(false);
  return (
    <>
      <a className={className} href={url} aria-label={label} onClick={os === "macOS" ? () => setSteps(true) : undefined}>
        <DownloadSimple className="ico" aria-hidden="true" />
        {children}
      </a>
      {steps && <FirstLaunchDialog onClose={() => setSteps(false)} />}
    </>
  );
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
      <DownloadLink os={os} url={PRIMARY_DOWNLOAD[os].url} className="btn btn-ghost">
        {HERO.download}
      </DownloadLink>
    </div>
  );
}

/** One download per system; the visitor's own is the filled button. */
export function DownloadButtons() {
  const os = useOs();
  return (
    <div className="dl">
      {DOWNLOAD_BUTTONS.map((d) => (
        <DownloadLink
          key={d.os}
          os={d.os}
          url={d.url}
          className={d.os === os ? "btn btn-amber" : "btn btn-ghost"}
          label={`Download Yardmaster for ${d.os} (${d.label})`}
        >
          {d.os}
        </DownloadLink>
      ))}
    </div>
  );
}

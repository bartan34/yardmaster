import { CLOSING, COMING_SOON, FIRST_LAUNCH, INSTALL, LINKS, RELEASED } from "../content";
import { DownloadButtons } from "../components/landing/DownloadActions";
import { CommandBox, SegCommand } from "../components/ui";

/** The last block: every way to install, and a download per system. While RELEASED
 * is false it says so instead (no command would work). */
export function Closing() {
  return (
    <section className="blk wrap" id="get" aria-labelledby="get-title">
      <div className="get rv">
        <h2 id="get-title">{CLOSING.title}</h2>
        {RELEASED ? (
          <div className="get-row">
            <SegCommand options={INSTALL} label="Install with" copyLabel="Copy the install command" />
            <DownloadButtons />
          </div>
        ) : (
          <p className="sub">
            {COMING_SOON.title} {COMING_SOON.body}
          </p>
        )}
        {RELEASED ? (
          <>
            <p className="fine">{CLOSING.note}</p>
            <CommandBox command={FIRST_LAUNCH.command} copyLabel="Copy the first launch command" />
            <p className="fine">
              {CLOSING.windows} <a href={LINKS.firstLaunch}>{CLOSING.noteLink}</a>.
            </p>
          </>
        ) : (
          <p className="fine">
            {COMING_SOON.closingNote} <a href={LINKS.safety}>{COMING_SOON.closingLink}</a>.
          </p>
        )}
      </div>
    </section>
  );
}

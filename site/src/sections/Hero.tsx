import { HERO } from "../content";
import { HeroActions } from "../components/landing/DownloadActions";
import { POPOVER, Shot } from "../components/ui";

/** Headline, one sentence, two actions, then the real app: the main window with the
 * menu bar popover over its corner. */
export function Hero() {
  const { title, window: win, popover } = HERO;
  return (
    <section className="hero wrap" aria-labelledby="hero-title">
      <h1 id="hero-title">
        {title.first}
        <br />
        {title.second} <em>{title.accent}</em>
      </h1>
      <div className="hero-row">
        <p className="sub">{HERO.lede}</p>
        <HeroActions />
      </div>
      <div className="stage">
        <div className="win">
          <Shot name={win.shot} alt={win.alt} eager />
        </div>
        <div className="pop">
          {/* Not eager: narrow screens hide the popover, and a lazy image there is never fetched. */}
          <Shot name={popover.shot} alt={popover.alt} {...POPOVER} />
        </div>
      </div>
    </section>
  );
}

import { useId, useState, type KeyboardEvent } from "react";
import { ArrowRight } from "@phosphor-icons/react";
import { FEATURES, FEATURES_TITLE } from "../content";
import { Shot, useTabKeys } from "../components/ui";

/**
 * The app's six tabs as six questions. Every question, sentence, and capture is in the
 * page from the start (stacked, one shown), so switching is a crossfade and the text
 * is there without scripts.
 */
export function Features() {
  const id = useId();
  const [active, setActive] = useState(0);
  const { refs, onKey } = useTabKeys(FEATURES.length, setActive);
  const current = FEATURES[active];

  /* Number keys pick a tab, as in the app, while the keyboard focus is inside this
     section (a page-wide single-key shortcut would fire for people who dictate). */
  const onDigit = (e: KeyboardEvent<HTMLElement>) => {
    if (e.metaKey || e.ctrlKey || e.altKey || !/^[1-9]$/.test(e.key)) return;
    const i = Number(e.key) - 1;
    if (i >= FEATURES.length) return;
    setActive(i);
    refs.current[i]?.focus();
  };

  return (
    <section className="blk wrap" id="features" aria-labelledby="features-title" onKeyDown={onDigit}>
      <h2 className="rv" id="features-title">
        {FEATURES_TITLE}
      </h2>
      <div className="tabs" role="tablist" aria-label="Features">
        {FEATURES.map((f, i) => {
          const on = i === active;
          return (
            <button
              key={f.id}
              ref={(el) => {
                refs.current[i] = el;
              }}
              type="button"
              role="tab"
              id={`${id}-t-${f.id}`}
              aria-controls={`${id}-panel`}
              aria-selected={on}
              tabIndex={on ? 0 : -1}
              onClick={() => setActive(i)}
              onKeyDown={(e) => onKey(e, i)}
            >
              <kbd aria-hidden="true">{i + 1}</kbd>
              {f.name}
            </button>
          );
        })}
      </div>
      <div className="panel rv" role="tabpanel" id={`${id}-panel`} aria-labelledby={`${id}-t-${current.id}`}>
        <div className="qs">
          {FEATURES.map((f, i) => (
            <div key={f.id} className={i === active ? "q on" : "q"}>
              <h3>{f.question}</h3>
              <p>{f.lead}</p>
              <a className="more" href={f.docs.href}>
                {f.docs.label}
                <ArrowRight className="ico" aria-hidden="true" />
              </a>
            </div>
          ))}
        </div>
        <div className="view">
          {FEATURES.map((f, i) => (
            <Shot
              key={f.id}
              className={i === active ? "on" : undefined}
              name={f.shot}
              alt={f.alt}
              hidden={i !== active}
            />
          ))}
        </div>
      </div>
    </section>
  );
}

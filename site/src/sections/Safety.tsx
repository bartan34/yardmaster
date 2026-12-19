import { ArrowRight } from "@phosphor-icons/react";
import { LINKS, SAFETY } from "../content";
import { Shot } from "../components/ui";

/** The five rules as a list, with the heading and a piece of the Hygiene capture
 * beside them (it stays in view while the list scrolls). */
export function Safety() {
  return (
    <section className="blk wrap" id="rules" aria-labelledby="rules-title">
      <div className="rules">
        <div className="rules-side rv">
          <h2 id="rules-title">{SAFETY.title}</h2>
          <div className="crop">
            <Shot name={SAFETY.proof.shot} alt={SAFETY.proof.alt} />
          </div>
          <a className="more" href={LINKS.safety}>
            {SAFETY.linkSafety}
            <ArrowRight className="ico" aria-hidden="true" />
          </a>
        </div>
        <div className="rv">
          {SAFETY.rules.map((r) => (
            <div className="rule" key={r.title}>
              <h3>{r.title}</h3>
              <p>{r.body}</p>
            </div>
          ))}
        </div>
      </div>
    </section>
  );
}

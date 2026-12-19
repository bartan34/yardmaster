import { GithubLogo } from "@phosphor-icons/react";
import { LINKS, OSS, type Contributor } from "../content";

/** License, how to help, and the people who did. `contributors` is read from GitHub
 * when the site builds; `null` means the build could not read it. */
export function OpenSource({ contributors }: { contributors: Contributor[] | null }) {
  const people = contributors ?? [];
  return (
    <section className="oss wrap" aria-labelledby="oss-title">
      <div className="oss-row rv">
        <div>
          <h2 id="oss-title">{OSS.title}</h2>
          <p>{OSS.lead}</p>
          <div className="oss-links">
            <a className="btn btn-ghost btn-sm" href={LINKS.github}>
              <GithubLogo className="ico" aria-hidden="true" />
              {OSS.star}
            </a>
            {OSS.links.map((l) => (
              <a key={l.href} className="more" href={l.href}>
                {l.label}
              </a>
            ))}
          </div>
        </div>
        <div className="wall">
          {people.length === 0 ? (
            <p>{OSS.wallEmpty}</p>
          ) : (
            <ul className="avatars" aria-label="Contributors">
              {people.map((p) => (
                <li key={p.login}>
                  <a href={p.href} title={p.login}>
                    <img
                      src={p.avatar}
                      alt={p.login}
                      width={40}
                      height={40}
                      loading="lazy"
                      decoding="async"
                      referrerPolicy="no-referrer"
                    />
                  </a>
                </li>
              ))}
            </ul>
          )}
          <a className="more" href={`${LINKS.github}/graphs/contributors`}>
            {OSS.wallMore}
          </a>
        </div>
      </div>
    </section>
  );
}

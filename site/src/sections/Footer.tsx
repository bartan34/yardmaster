import { AFFILIATION, LINKS } from "../content";

export function Footer() {
  return (
    <footer className="foot">
      <div className="wrap">
        <p>{AFFILIATION}</p>
        <nav aria-label="Footer">
          <a href={LINKS.docs}>Docs</a>
          <a href={LINKS.github}>GitHub</a>
          <a href={LINKS.changelog}>Changelog</a>
          <a href={LINKS.security}>Security</a>
          <a href={LINKS.license}>MIT license</a>
        </nav>
      </div>
    </footer>
  );
}

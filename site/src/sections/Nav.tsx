import { GithubLogo } from "@phosphor-icons/react";
import { LINKS } from "../content";

export function Nav() {
  return (
    <header className="nav">
      <div className="wrap">
        <a className="brand" href="/" aria-label="Yardmaster home">
          <img src="/favicon.svg" alt="" width="24" height="24" />
          yardmaster
        </a>
        <nav aria-label="Main">
          <a href="#features">Features</a>
          <a href="#agent">MCP</a>
          <a href="#rules">Safety</a>
          <a href={LINKS.docs}>Docs</a>
        </nav>
        <div className="nav-r">
          <a className="nav-docs" href={LINKS.docs}>
            Docs
          </a>
          <a className="gh" href={LINKS.github} aria-label="Yardmaster on GitHub">
            <GithubLogo className="ico" aria-hidden="true" />
          </a>
          <a className="btn btn-amber btn-sm" href="#get">
            Install
          </a>
        </div>
      </div>
    </header>
  );
}

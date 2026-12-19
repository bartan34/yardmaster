import { ArrowRight } from "@phosphor-icons/react";
import { INTERFACES } from "../content";
import { POPOVER, Rich, Shot } from "../components/ui";

/** The tray app, the CLI, and the MCP server: one tall tile and two beside it. */
export function Interfaces() {
  const { app, cli, mcp } = INTERFACES;
  return (
    <section className="blk wrap" id="ways" aria-labelledby="ways-title">
      <h2 className="rv" id="ways-title">
        {INTERFACES.title}
      </h2>
      <div className="bento">
        <article className="tile tray rv">
          <p className="bin">{app.bin}</p>
          <h3>{app.title}</h3>
          <p>{app.body}</p>
          <div className="pops">
            {app.popovers.map((p) => (
              <div key={p.shot}>
                <Shot name={p.shot} alt={p.alt} {...POPOVER} />
              </div>
            ))}
          </div>
        </article>

        <article className="tile rv">
          <p className="bin">{cli.bin}</p>
          <h3>{cli.title}</h3>
          <p>
            <Rich text={cli.body} />
          </p>
          <ul className="cmds">
            {cli.sample.map(([cmd, note]) => (
              <li key={cmd}>
                <code>{cmd}</code>
                <span>{note}</span>
              </li>
            ))}
          </ul>
          <a className="more" href={cli.link.href}>
            {cli.link.label}
            <ArrowRight className="ico" aria-hidden="true" />
          </a>
        </article>

        <article className="tile mcp-tile rv">
          <p className="bin">{mcp.bin}</p>
          <h3>{mcp.title}</h3>
          <p>
            <Rich text={mcp.body} />
          </p>
          <a className="more" href={mcp.link.href}>
            {mcp.link.label}
            <ArrowRight className="ico" aria-hidden="true" />
          </a>
        </article>
      </div>
    </section>
  );
}

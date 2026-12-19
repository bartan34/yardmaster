import { useId, useState } from "react";
import { ArrowRight } from "@phosphor-icons/react";
import { ASK, LINKS } from "../content";
import { SegCommand, useTabKeys } from "../components/ui";

/** Sample conversations with an agent connected to the MCP server: the request, each
 * tool call with what came back, and the agent's answer. All four are in the page;
 * the picker shows one. */
function Conversations() {
  const id = useId();
  const [active, setActive] = useState(0);
  const { refs, onKey } = useTabKeys(ASK.chats.length, setActive);
  const current = ASK.chats[active];

  return (
    <div className="rv">
      <div className="chips" role="tablist" aria-label="Sample requests">
        {ASK.chats.map((c, i) => {
          const on = i === active;
          return (
            <button
              key={c.id}
              ref={(el) => {
                refs.current[i] = el;
              }}
              type="button"
              role="tab"
              id={`${id}-t-${c.id}`}
              aria-controls={`${id}-panel`}
              aria-selected={on}
              tabIndex={on ? 0 : -1}
              onClick={() => setActive(i)}
              onKeyDown={(e) => onKey(e, i)}
            >
              {c.topic}
            </button>
          );
        })}
      </div>
      <div className="talk" role="tabpanel" id={`${id}-panel`} aria-labelledby={`${id}-t-${current.id}`}>
        {ASK.chats.map((c, i) => (
          <div key={c.id} className={i === active ? "chat on" : "chat"}>
            <p className="you">
              <span className="sr-only">You: </span>
              {c.prompt}
            </p>
            <ul className="calls">
              {c.calls.map((call, k) => (
                <li key={`${call.tool}${k}`}>
                  <span className="sr-only">Tool call: </span>
                  <a href={`${LINKS.mcpDocs}#${call.tool}`}>{call.tool}</a>
                  <span>{call.args}</span>
                  <em>{call.result}</em>
                </li>
              ))}
            </ul>
            <p className="say">
              <span className="sr-only">Agent: </span>
              {c.reply}
            </p>
          </div>
        ))}
      </div>
      <p className="note">{ASK.sample}</p>
    </div>
  );
}

/** "Do it yourself, or ask your agent": how to connect the MCP server, beside what an
 * agent does with it. */
export function AskAgent() {
  return (
    <section className="blk wrap" id="agent" aria-labelledby="agent-title">
      <div className="ask">
        <div className="rv">
          <h2 id="agent-title">{ASK.title}</h2>
          <p className="sub">{ASK.lead}</p>
          <SegCommand options={ASK.connect} label="Connect an agent" copyLabel="Copy the connect command" />
          <p className="fine">{ASK.noWrites}</p>
          <a className="more" href={LINKS.mcpDocs}>
            {ASK.reference}
            <ArrowRight className="ico" aria-hidden="true" />
          </a>
        </div>
        <Conversations />
      </div>
    </section>
  );
}

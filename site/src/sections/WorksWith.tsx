import { siClaude, siCursor, siGooglegemini, siKimi, siOpencode, siPi, siQwen } from "simple-icons";
import { WORKS_WITH } from "../content";
import { BrandMark } from "../components/ui";

interface Agent {
  name: string;
  /** A simple-icons path (CC0), or a short wordmark when the agent has no mark there. */
  path?: string;
  wordmark?: string;
}

const AGENTS: Agent[] = [
  { name: "Claude Code", path: siClaude.path },
  { name: "Codex", wordmark: ">_" },
  { name: "Gemini CLI", path: siGooglegemini.path },
  { name: "OpenCode", path: siOpencode.path },
  { name: "Cursor", path: siCursor.path },
  { name: "Antigravity", wordmark: "AG" },
  { name: "Pi", path: siPi.path },
  { name: "Qwen Code", path: siQwen.path },
  { name: "Kimi Code", path: siKimi.path },
];

export function WorksWith() {
  return (
    <section className="agents wrap" aria-labelledby="works-title">
      <h2 id="works-title">{WORKS_WITH.title}</h2>
      <ul>
        {AGENTS.map((a) => (
          <li key={a.name}>
            {a.path ? (
              <BrandMark path={a.path} />
            ) : (
              <span className="wm" aria-hidden="true">
                {a.wordmark}
              </span>
            )}
            {a.name}
          </li>
        ))}
      </ul>
    </section>
  );
}

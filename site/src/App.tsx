import { AskAgent } from "./sections/AskAgent";
import { Closing } from "./sections/Closing";
import { Features } from "./sections/Features";
import { Footer } from "./sections/Footer";
import { Hero } from "./sections/Hero";
import { Interfaces } from "./sections/Interfaces";
import { Nav } from "./sections/Nav";
import { OpenSource } from "./sections/OpenSource";
import { Safety } from "./sections/Safety";
import { WorksWith } from "./sections/WorksWith";
import type { Contributor } from "./content";

export function App({ contributors }: { contributors: Contributor[] | null }) {
  return (
    <>
      <a className="skip" href="#main">
        Skip to content
      </a>
      <Nav />
      <main id="main">
        <Hero />
        <WorksWith />
        <Features />
        <Interfaces />
        <AskAgent />
        <Safety />
        <OpenSource contributors={contributors} />
        <Closing />
      </main>
      <Footer />
    </>
  );
}

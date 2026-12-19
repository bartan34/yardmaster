import { StrictMode } from "react";
import { App } from "./App";
import type { Contributor } from "./content";

/** The landing page as one React island (mounted by src/pages/index.astro). */
export function Landing({ contributors = null }: { contributors?: Contributor[] | null }) {
  return (
    <StrictMode>
      <App contributors={contributors} />
    </StrictMode>
  );
}

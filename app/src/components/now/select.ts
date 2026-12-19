/** A full hairline ring in the primary hue: the selected item's edge. */
export const SELECTED_RING = "shadow-[inset_0_0_0_1px_color-mix(in_oklab,var(--primary)_42%,transparent)]";

/**
 * The selected row or cell: the selection wash and a full hairline ring. Never a side
 * stripe or bar (no left accent borders anywhere).
 */
export const SELECTED = `bg-selected ${SELECTED_RING}`;

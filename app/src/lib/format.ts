// Number formatting for the Usage page. Rust sends raw numbers there; the page words
// them in the user's language here, and only here.

const UNITS = ["K", "M", "B", "T"] as const;

/** Fraction digits that keep three significant digits: 983, 40.5, 8.83. */
function digits(v: number): number {
  const a = Math.abs(v);
  return a >= 100 ? 0 : a >= 10 ? 1 : 2;
}

function trimmed(v: number, lang: string): string {
  return v.toLocaleString(lang, { maximumFractionDigits: digits(v), useGrouping: false });
}

/**
 * A token count in three significant digits with a unit chosen after rounding: 983,
 * 8.83K, 40.5M, 1.2B (so 999,950 reads 1M, not 1000K). Idea from T3 Code's usage
 * formatter (github.com/pingdotgg/t3code, MIT License).
 */
export function fmtTok(value: number, lang: string): string {
  const v = Math.round(value);
  if (Math.abs(v) < 1000) return v.toLocaleString(lang);
  let s = v / 1000;
  let i = 0;
  const rounded = (x: number) => Number(x.toFixed(digits(x)));
  while (Math.abs(rounded(s)) >= 1000 && i < UNITS.length - 1) {
    s /= 1000;
    i += 1;
  }
  return `${trimmed(rounded(s), lang)}${UNITS[i] ?? ""}`;
}

/** A 0–1 share with one decimal: 42.5 %, `<0.1 %` for a sliver above zero. */
export function fmtPct(share: number, lang: string): string {
  const pct = new Intl.NumberFormat(lang, { style: "percent", minimumFractionDigits: 1, maximumFractionDigits: 1 });
  if (share > 0 && share < 0.001) return `<${pct.format(0.001)}`;
  return pct.format(share);
}

export type BucketStep = "hour" | "day" | "month";

/** A bucket's start as a short axis label and a long tooltip title, in local time. */
export function bucketLabel(step: BucketStep, startMs: number, lang: string): { short: string; long: string } {
  const d = new Date(startMs);
  if (step === "hour") {
    const clock = (at: Date) => at.toLocaleTimeString(lang, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
    const day = d.toLocaleDateString(lang, { weekday: "short", day: "numeric", month: "short" });
    return { short: clock(d), long: `${day} ${clock(d)}–${clock(new Date(startMs + 3_600_000))}` };
  }
  if (step === "day") {
    return {
      short: d.toLocaleDateString(lang, { day: "numeric", month: "short" }),
      long: d.toLocaleDateString(lang, { weekday: "short", day: "numeric", month: "short" }),
    };
  }
  return {
    short: d.toLocaleDateString(lang, { month: "short", year: "2-digit" }),
    long: d.toLocaleDateString(lang, { month: "long", year: "numeric" }),
  };
}

/** Short weekday name, 0 being Monday. */
export function weekdayName(weekday: number, lang: string): string {
  // 1 January 2024 was a Monday.
  return new Date(2024, 0, 1 + weekday).toLocaleDateString(lang, { weekday: "short" });
}

/** `14:00` for an hour of the day. */
export function hourName(hour: number, lang: string): string {
  return new Date(2024, 0, 1, hour).toLocaleTimeString(lang, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
}

/** A whole percentage from a 0–1 share: 12 %. */
export function fmtWholePct(share: number, lang: string): string {
  return new Intl.NumberFormat(lang, { style: "percent", maximumFractionDigits: 0 }).format(share);
}
